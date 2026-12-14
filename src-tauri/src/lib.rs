//! Tomahawk desktop app: window, tray icon, and the commands the UI calls.
//! All real work happens in `tomahawk-core`.

use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use tomahawk_core::catalog::{ComponentKind, Release};
use tomahawk_core::engine::{ComponentInfo, Overview};
use tomahawk_core::git::GitStatus;
use tomahawk_core::layout::Layout;
use tomahawk_core::settings::{Settings, SiteOverride};
use tomahawk_core::sites::Site;
use tomahawk_core::{Engine, EventSink};

struct AppState {
    engine: Arc<Engine>,
}

struct TauriSink(AppHandle);

impl EventSink for TauriSink {
    fn emit(&self, event: &str, payload: Value) {
        let _ = self.0.emit(event, payload);
    }
}

type CmdResult<T> = Result<T, String>;

/// Run blocking engine work off the UI thread.
async fn blocking<T, F>(state: &State<'_, AppState>, f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(Arc<Engine>) -> anyhow::Result<T> + Send + 'static,
{
    let engine = state.engine.clone();
    tauri::async_runtime::spawn_blocking(move || f(engine))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

fn kind(s: &str) -> anyhow::Result<ComponentKind> {
    ComponentKind::parse(s).ok_or_else(|| anyhow::anyhow!("unknown component {s}"))
}

// ------------------------------------------------------------------ commands

#[tauri::command]
async fn overview(state: State<'_, AppState>) -> CmdResult<Overview> {
    blocking(&state, |e| Ok(e.overview())).await
}

#[tauri::command]
async fn components(state: State<'_, AppState>) -> CmdResult<Vec<ComponentInfo>> {
    blocking(&state, |e| Ok(e.components())).await
}

#[tauri::command]
async fn available(state: State<'_, AppState>, component: String) -> CmdResult<Vec<Release>> {
    blocking(&state, move |e| e.available(kind(&component)?)).await
}

#[tauri::command]
async fn install(state: State<'_, AppState>, component: String, version: String) -> CmdResult<()> {
    blocking(&state, move |e| e.install(kind(&component)?, &version)).await
}

#[tauri::command]
async fn install_from(state: State<'_, AppState>, component: String, version: String, url: String) -> CmdResult<()> {
    blocking(&state, move |e| e.install_from(kind(&component)?, &version, &url)).await
}

#[tauri::command]
async fn uninstall(state: State<'_, AppState>, component: String, version: String) -> CmdResult<()> {
    blocking(&state, move |e| e.uninstall(kind(&component)?, &version)).await
}

#[tauri::command]
async fn quick_setup(state: State<'_, AppState>) -> CmdResult<()> {
    blocking(&state, |e| e.quick_setup()).await
}

#[tauri::command]
async fn get_settings(state: State<'_, AppState>) -> CmdResult<Settings> {
    blocking(&state, |e| Ok(e.settings())).await
}

#[tauri::command]
async fn save_settings(state: State<'_, AppState>, settings: Settings) -> CmdResult<()> {
    blocking(&state, move |e| e.update_settings(settings)).await
}

#[tauri::command]
async fn sites(state: State<'_, AppState>) -> CmdResult<Vec<Site>> {
    blocking(&state, |e| Ok(e.sites())).await
}

#[tauri::command]
async fn create_site(
    state: State<'_, AppState>,
    name: String,
    git_url: Option<String>,
    branch: Option<String>,
) -> CmdResult<Site> {
    blocking(&state, move |e| e.create_site(&name, git_url.as_deref(), branch.as_deref())).await
}

#[tauri::command]
async fn delete_site(state: State<'_, AppState>, name: String) -> CmdResult<()> {
    blocking(&state, move |e| e.delete_site(&name)).await
}

#[tauri::command]
async fn update_site(state: State<'_, AppState>, name: String, site: SiteOverride) -> CmdResult<()> {
    blocking(&state, move |e| e.update_site(&name, site)).await
}

#[tauri::command]
async fn site_setup_commands(state: State<'_, AppState>, name: String) -> CmdResult<Vec<String>> {
    blocking(&state, move |e| e.site_setup_commands(&name)).await
}

#[tauri::command]
async fn git_status(state: State<'_, AppState>, site: String) -> CmdResult<GitStatus> {
    blocking(&state, move |e| e.git_status(&site)).await
}

#[tauri::command]
async fn git_pull(state: State<'_, AppState>, site: String) -> CmdResult<String> {
    blocking(&state, move |e| e.git_pull(&site)).await
}

#[tauri::command]
async fn git_fetch(state: State<'_, AppState>, site: String) -> CmdResult<String> {
    blocking(&state, move |e| e.git_fetch(&site)).await
}

#[tauri::command]
async fn git_branches(state: State<'_, AppState>, site: String) -> CmdResult<Vec<String>> {
    blocking(&state, move |e| e.git_branches(&site)).await
}

#[tauri::command]
async fn git_checkout(state: State<'_, AppState>, site: String, branch: String) -> CmdResult<String> {
    blocking(&state, move |e| e.git_checkout(&site, &branch)).await
}

#[tauri::command]
async fn git_pull_all(state: State<'_, AppState>) -> CmdResult<Vec<Value>> {
    blocking(&state, |e| {
        Ok(e.git_pull_all()
            .into_iter()
            .map(|(site, r)| match r {
                Ok(msg) => json!({ "site": site, "ok": true, "message": msg }),
                Err(err) => json!({ "site": site, "ok": false, "message": err }),
            })
            .collect())
    })
    .await
}

#[tauri::command]
async fn git_version(state: State<'_, AppState>) -> CmdResult<String> {
    blocking(&state, |e| e.git()?.version()).await
}

#[tauri::command]
async fn start_service(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    blocking(&state, move |e| e.start(&id)).await
}

#[tauri::command]
async fn stop_service(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    blocking(&state, move |e| e.stop(&id)).await
}

#[tauri::command]
async fn restart_service(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    blocking(&state, move |e| e.restart(&id)).await
}

#[tauri::command]
async fn start_all(state: State<'_, AppState>) -> CmdResult<()> {
    blocking(&state, |e| e.start_all()).await
}

#[tauri::command]
async fn stop_all(state: State<'_, AppState>) -> CmdResult<()> {
    blocking(&state, |e| e.stop_all()).await
}

#[tauri::command]
async fn trust_ca(state: State<'_, AppState>) -> CmdResult<()> {
    blocking(&state, |e| e.trust_ca()).await
}

#[tauri::command]
async fn sync_hosts(state: State<'_, AppState>) -> CmdResult<()> {
    blocking(&state, |e| e.sync_hosts()).await
}

#[tauri::command]
async fn regenerate(state: State<'_, AppState>) -> CmdResult<String> {
    blocking(&state, |e| e.regenerate()).await
}

#[tauri::command]
async fn site_db(state: State<'_, AppState>, site: String) -> CmdResult<Option<tomahawk_core::sitedb::Credentials>> {
    blocking(&state, move |e| e.site_db(&site)).await
}

#[tauri::command]
async fn site_db_create(state: State<'_, AppState>, site: String, engine: String) -> CmdResult<tomahawk_core::sitedb::Credentials> {
    blocking(&state, move |e| {
        let engine = tomahawk_core::settings::DbEngine::ALL
            .into_iter()
            .find(|x| x.id() == engine)
            .ok_or_else(|| anyhow::anyhow!("unknown database engine {engine}"))?;
        e.site_db_create(&site, engine)
    })
    .await
}

#[tauri::command]
async fn site_db_drop(state: State<'_, AppState>, site: String) -> CmdResult<()> {
    blocking(&state, move |e| e.site_db_drop(&site)).await
}

#[tauri::command]
async fn site_log(state: State<'_, AppState>, site: String, kind: String, lines: Option<usize>) -> CmdResult<String> {
    blocking(&state, move |e| e.site_log(&site, &kind, lines.unwrap_or(300))).await
}

#[tauri::command]
async fn site_error_counts(state: State<'_, AppState>) -> CmdResult<std::collections::BTreeMap<String, usize>> {
    blocking(&state, |e| Ok(e.site_error_counts())).await
}

#[tauri::command]
async fn dns_enable(state: State<'_, AppState>) -> CmdResult<String> {
    blocking(&state, |e| e.enable_dns()).await
}

#[tauri::command]
async fn dns_disable(state: State<'_, AppState>) -> CmdResult<()> {
    blocking(&state, |e| e.disable_dns()).await
}

#[tauri::command]
async fn dns_test(state: State<'_, AppState>) -> CmdResult<String> {
    blocking(&state, |e| e.dns_test()).await
}

#[tauri::command]
async fn reset_php_ini(state: State<'_, AppState>, version: String) -> CmdResult<String> {
    blocking(&state, move |e| Ok(e.reset_php_ini(&version)?.display().to_string())).await
}

#[tauri::command]
async fn edit_php_ini(app: AppHandle, state: State<'_, AppState>, version: String) -> CmdResult<()> {
    let path = blocking(&state, move |e| e.php_ini_path(&version)).await?;
    app.opener().open_path(path.display().to_string(), None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
async fn open_terminal(state: State<'_, AppState>, site: Option<String>) -> CmdResult<()> {
    blocking(&state, move |e| e.open_terminal(site.as_deref())).await
}

#[tauri::command]
async fn log_files(state: State<'_, AppState>) -> CmdResult<Vec<String>> {
    blocking(&state, |e| Ok(e.log_files())).await
}

#[tauri::command]
async fn log_tail(state: State<'_, AppState>, name: String, lines: Option<usize>) -> CmdResult<String> {
    blocking(&state, move |e| e.log_tail(&name, lines.unwrap_or(300))).await
}

#[tauri::command]
fn open_path(app: AppHandle, path: String) -> CmdResult<()> {
    app.opener().open_path(path, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
fn open_url(app: AppHandle, url: String) -> CmdResult<()> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("only web addresses can be opened".into());
    }
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
async fn pick_folder(app: AppHandle) -> CmdResult<Option<String>> {
    let picked = tauri::async_runtime::spawn_blocking(move || app.dialog().file().blocking_pick_folder())
        .await
        .map_err(|e| e.to_string())?;
    Ok(picked.map(|p| p.to_string()))
}

#[tauri::command]
fn app_info(app: AppHandle, state: State<'_, AppState>) -> Value {
    json!({
        "version": app.package_info().version.to_string(),
        "root": state.engine.layout().root,
        "rootOverride": root_override_file(&app).and_then(|f| std::fs::read_to_string(f).ok()),
    })
}

/// Change the Tomahawk folder (takes effect after restarting the app).
#[tauri::command]
fn set_root(app: AppHandle, path: String) -> CmdResult<()> {
    let file = root_override_file(&app).ok_or("no config folder")?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(file, path.trim()).map_err(|e| e.to_string())
}

#[tauri::command]
fn restart_app(app: AppHandle, state: State<'_, AppState>) {
    let _ = state.engine.stop_all();
    app.restart();
}


// ------------------------------------------------------------------ TomaCord

#[tauri::command]
async fn bots(state: State<'_, AppState>) -> CmdResult<Vec<tomahawk_core::engine::BotInfo>> {
    blocking(&state, |e| Ok(e.bots())).await
}

#[tauri::command]
async fn bot_create(state: State<'_, AppState>, name: String) -> CmdResult<String> {
    blocking(&state, move |e| e.bot_create(&name)).await
}

#[tauri::command]
async fn bot_import_folder(state: State<'_, AppState>, path: String, name: Option<String>) -> CmdResult<String> {
    blocking(&state, move |e| e.bot_import_folder(std::path::Path::new(&path), name.as_deref())).await
}

#[tauri::command]
async fn bot_import_git(state: State<'_, AppState>, url: String, branch: Option<String>, name: Option<String>) -> CmdResult<String> {
    blocking(&state, move |e| e.bot_import_git(&url, branch.as_deref(), name.as_deref())).await
}

#[tauri::command]
async fn bot_import_file(state: State<'_, AppState>, path: String) -> CmdResult<String> {
    blocking(&state, move |e| e.bot_import_file(std::path::Path::new(&path))).await
}

/// Ask where to save, then export. Returns the saved path (None if cancelled).
#[tauri::command]
async fn bot_export(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<Option<String>> {
    let name = format!("{id}.tomacord");
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog().file().set_file_name(&name).add_filter("TomaCord bot", &["tomacord"]).blocking_save_file()
    })
    .await
    .map_err(|e| e.to_string())?;
    let Some(dest) = picked.map(|p| p.to_string()) else { return Ok(None) };
    let d2 = dest.clone();
    blocking(&state, move |e| e.bot_export(&id, std::path::Path::new(&d2))).await?;
    Ok(Some(dest))
}

#[tauri::command]
async fn bot_remove(state: State<'_, AppState>, id: String, delete_files: bool) -> CmdResult<()> {
    blocking(&state, move |e| e.bot_remove(&id, delete_files)).await
}

#[tauri::command]
async fn bot_update(
    state: State<'_, AppState>,
    id: String,
    auto_start: bool,
    token_env: Option<String>,
    start_command: Option<String>,
) -> CmdResult<()> {
    blocking(&state, move |e| e.bot_update(&id, auto_start, token_env, start_command)).await
}

#[tauri::command]
async fn bot_manifest(state: State<'_, AppState>, id: String) -> CmdResult<tomahawk_core::bots::Manifest> {
    blocking(&state, move |e| e.bot_manifest(&id)).await
}

#[tauri::command]
async fn bot_save_manifest(
    state: State<'_, AppState>,
    id: String,
    manifest: tomahawk_core::bots::Manifest,
) -> CmdResult<tomahawk_core::bots::Manifest> {
    blocking(&state, move |e| e.bot_save_manifest(&id, manifest)).await
}

#[tauri::command]
async fn bot_code(state: State<'_, AppState>, id: String, group: String, name: String) -> CmdResult<String> {
    blocking(&state, move |e| e.bot_code(&id, &group, &name)).await
}

#[tauri::command]
async fn bot_save_code(state: State<'_, AppState>, id: String, group: String, name: String, code: String) -> CmdResult<()> {
    blocking(&state, move |e| e.bot_save_code(&id, &group, &name, &code)).await
}

#[tauri::command]
async fn bot_set_token(state: State<'_, AppState>, id: String, token: String) -> CmdResult<tomahawk_core::bots::Identity> {
    blocking(&state, move |e| e.bot_set_token(&id, &token)).await
}

#[tauri::command]
async fn bot_clear_token(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    blocking(&state, move |e| e.bot_clear_token(&id)).await
}

#[tauri::command]
async fn bot_identity(state: State<'_, AppState>, id: String) -> CmdResult<tomahawk_core::bots::Identity> {
    blocking(&state, move |e| e.bot_identity(&id)).await
}

#[tauri::command]
async fn bot_set_identity(
    state: State<'_, AppState>,
    id: String,
    username: Option<String>,
    avatar_path: Option<String>,
) -> CmdResult<tomahawk_core::bots::Identity> {
    blocking(&state, move |e| {
        e.bot_set_identity(&id, username.as_deref(), avatar_path.as_deref().map(std::path::Path::new))
    })
    .await
}

#[tauri::command]
async fn bot_start(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    blocking(&state, move |e| e.bot_start(&id)).await
}

#[tauri::command]
async fn bot_stop(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    blocking(&state, move |e| e.bot_stop(&id)).await
}

#[tauri::command]
async fn bot_restart(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    blocking(&state, move |e| e.bot_restart(&id)).await
}

/// File picker with an optional filter, e.g. ("Images", ["png","jpg"]).
#[tauri::command]
async fn pick_file(app: AppHandle, filter_name: Option<String>, extensions: Option<Vec<String>>) -> CmdResult<Option<String>> {
    let picked = tauri::async_runtime::spawn_blocking(move || {
        let mut d = app.dialog().file();
        if let (Some(n), Some(ext)) = (filter_name, extensions) {
            let ext: Vec<&str> = ext.iter().map(String::as_str).collect();
            d = d.add_filter(n, &ext);
        }
        d.blocking_pick_file()
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(picked.map(|p| p.to_string()))
}

// ------------------------------------------------------------------ Tailscale

#[tauri::command]
async fn tailscale_overview(state: State<'_, AppState>) -> CmdResult<tomahawk_core::engine::TailscaleOverview> {
    blocking(&state, |e| Ok(e.tailscale())).await
}

#[tauri::command]
async fn site_share(state: State<'_, AppState>, site: String, mode: String) -> CmdResult<tomahawk_core::engine::ShareResult> {
    blocking(&state, move |e| e.site_share(&site, &mode)).await
}

// ------------------------------------------------------------------ TomaCraft

use tomahawk_core::craft;

#[tauri::command]
async fn tomacraft_enable(state: State<'_, AppState>, on: bool) -> CmdResult<()> {
    blocking(&state, move |e| e.set_tomacraft(on)).await
}

#[tauri::command]
async fn craft_servers(state: State<'_, AppState>) -> CmdResult<Vec<craft::ServerInfo>> {
    blocking(&state, |e| Ok(e.craft_servers())).await
}

#[tauri::command]
async fn craft_versions(state: State<'_, AppState>, loader: String) -> CmdResult<Vec<String>> {
    blocking(&state, move |_| {
        let l = craft::Loader::parse(&loader).ok_or_else(|| anyhow::anyhow!("unknown server type {loader}"))?;
        craft::sources::versions(l)
    })
    .await
}

#[tauri::command]
async fn craft_create(state: State<'_, AppState>, req: craft::CreateRequest) -> CmdResult<String> {
    blocking(&state, move |e| e.craft().create(req)).await
}

#[tauri::command]
async fn craft_import_folder(state: State<'_, AppState>, path: String, name: Option<String>, copy: bool) -> CmdResult<String> {
    blocking(&state, move |e| craft::import::folder(e.craft(), std::path::Path::new(&path), name.as_deref(), copy)).await
}

#[tauri::command]
async fn craft_import_mrpack(state: State<'_, AppState>, path: String, name: Option<String>, eula: bool) -> CmdResult<String> {
    blocking(&state, move |e| craft::import::mrpack(e.craft(), std::path::Path::new(&path), name.as_deref(), eula)).await
}

#[tauri::command]
async fn craft_import_modrinth(state: State<'_, AppState>, project: String, eula: bool) -> CmdResult<String> {
    blocking(&state, move |e| craft::import::modrinth_pack(e.craft(), &project, eula)).await
}

#[tauri::command]
async fn craft_import_pack(state: State<'_, AppState>, path: String, name: Option<String>, eula: bool) -> CmdResult<String> {
    blocking(&state, move |e| craft::import::server_pack(e.craft(), std::path::Path::new(&path), name.as_deref(), eula)).await
}

#[tauri::command]
async fn craft_start(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    blocking(&state, move |e| e.craft().start(&id)).await
}

#[tauri::command]
async fn craft_stop(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    blocking(&state, move |e| e.craft().stop(&id)).await
}

#[tauri::command]
async fn craft_restart(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    blocking(&state, move |e| e.craft().restart(&id)).await
}

#[tauri::command]
async fn craft_kill(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    blocking(&state, move |e| e.craft().kill(&id)).await
}

#[tauri::command]
async fn craft_console(state: State<'_, AppState>, id: String, after: u64) -> CmdResult<craft::ConsoleChunk> {
    blocking(&state, move |e| Ok(e.craft().console(&id, after))).await
}

#[tauri::command]
async fn craft_send(state: State<'_, AppState>, id: String, command: String) -> CmdResult<()> {
    blocking(&state, move |e| e.craft().send_from_console(&id, &command)).await
}

#[tauri::command]
async fn craft_accept_eula(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    blocking(&state, move |e| e.craft().accept_eula(&id)).await
}

#[tauri::command]
async fn craft_clear_error(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    blocking(&state, move |e| {
        e.craft().clear_error(&id);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn craft_update(state: State<'_, AppState>, id: String, update: craft::ServerUpdate) -> CmdResult<()> {
    blocking(&state, move |e| e.craft().update(&id, update)).await
}

#[tauri::command]
async fn craft_properties(state: State<'_, AppState>, id: String) -> CmdResult<Vec<(String, String)>> {
    blocking(&state, move |e| e.craft().properties(&id)).await
}

#[tauri::command]
async fn craft_set_properties(state: State<'_, AppState>, id: String, changes: Vec<(String, String)>) -> CmdResult<()> {
    blocking(&state, move |e| e.craft().set_properties(&id, changes)).await
}

#[tauri::command]
async fn craft_change_version(state: State<'_, AppState>, id: String, version: String) -> CmdResult<()> {
    blocking(&state, move |e| e.craft().change_version(&id, &version)).await
}

#[tauri::command]
async fn craft_remove(state: State<'_, AppState>, id: String, delete_files: bool) -> CmdResult<()> {
    blocking(&state, move |e| e.craft().remove(&id, delete_files)).await
}

#[tauri::command]
async fn craft_jars(state: State<'_, AppState>, id: String) -> CmdResult<Vec<String>> {
    blocking(&state, move |e| Ok(craft::import::list_jars(&e.craft().server(&id)?.path))).await
}

#[tauri::command]
async fn craft_players(state: State<'_, AppState>, id: String) -> CmdResult<craft::players::PlayerLists> {
    blocking(&state, move |e| craft::players::lists(e.craft(), &id)).await
}

#[tauri::command]
async fn craft_player(state: State<'_, AppState>, id: String, action: String, name: String, reason: Option<String>) -> CmdResult<String> {
    blocking(&state, move |e| craft::players::act(e.craft(), &id, &action, &name, reason.as_deref().unwrap_or(""))).await
}

#[tauri::command]
async fn craft_backups(state: State<'_, AppState>, id: String) -> CmdResult<Vec<craft::backup::BackupFile>> {
    blocking(&state, move |e| craft::backup::list(e.craft(), &id)).await
}

#[tauri::command]
async fn craft_backup(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    blocking(&state, move |e| craft::backup::start(e.craft(), &id, false)).await
}

#[tauri::command]
async fn craft_restore(state: State<'_, AppState>, id: String, name: String) -> CmdResult<()> {
    blocking(&state, move |e| craft::backup::restore(e.craft(), &id, &name)).await
}

#[tauri::command]
async fn craft_backup_delete(state: State<'_, AppState>, id: String, name: String) -> CmdResult<()> {
    blocking(&state, move |e| craft::backup::delete(e.craft(), &id, &name)).await
}

#[tauri::command]
async fn craft_addons(state: State<'_, AppState>, id: String) -> CmdResult<Vec<craft::modrinth::Installed>> {
    blocking(&state, move |e| craft::modrinth::installed(e.craft(), &id)).await
}

#[tauri::command]
async fn craft_addon_search(state: State<'_, AppState>, id: String, query: String, offset: u32) -> CmdResult<craft::modrinth::Page> {
    blocking(&state, move |e| craft::modrinth::search(e.craft(), &id, &query, offset)).await
}

#[tauri::command]
async fn craft_addon_install(state: State<'_, AppState>, id: String, project: String) -> CmdResult<()> {
    blocking(&state, move |e| craft::modrinth::install(e.craft(), &id, &project)).await
}

#[tauri::command]
async fn craft_addon_remove(state: State<'_, AppState>, id: String, file: String) -> CmdResult<()> {
    blocking(&state, move |e| craft::modrinth::remove(e.craft(), &id, &file)).await
}

#[tauri::command]
async fn craft_addon_toggle(state: State<'_, AppState>, id: String, file: String, enabled: bool) -> CmdResult<()> {
    blocking(&state, move |e| craft::modrinth::set_enabled(e.craft(), &id, &file, enabled)).await
}

#[tauri::command]
async fn craft_modpacks(state: State<'_, AppState>, query: String, offset: u32) -> CmdResult<craft::modrinth::Page> {
    blocking(&state, move |_| craft::modrinth::search_modpacks(&query, offset)).await
}

#[tauri::command]
async fn craft_set_bridge(state: State<'_, AppState>, id: String, bridge: Option<craft::Bridge>) -> CmdResult<()> {
    blocking(&state, move |e| e.craft_set_bridge(&id, bridge)).await
}

#[tauri::command]
async fn craft_java(state: State<'_, AppState>) -> CmdResult<Vec<(u32, String)>> {
    blocking(&state, |e| Ok(craft::java::installed(e.layout()))).await
}

#[tauri::command]
async fn craft_java_remove(state: State<'_, AppState>, major: u32) -> CmdResult<()> {
    blocking(&state, move |e| {
        let in_use = e
            .craft()
            .running_ids()
            .iter()
            .filter_map(|id| e.craft().server(id).ok())
            .any(|s| s.java_major_offline() == major);
        if in_use {
            anyhow::bail!("a running server uses Java {major}");
        }
        craft::java::remove(e.layout(), major)
    })
    .await
}

// ------------------------------------------------------------------ updates

#[derive(serde::Serialize)]
struct UpdateInfo {
    current: String,
    available: Option<String>,
    notes: Option<String>,
    date: Option<String>,
}

#[tauri::command]
async fn update_check(app: AppHandle) -> CmdResult<UpdateInfo> {
    use tauri_plugin_updater::UpdaterExt;
    let current = app.package_info().version.to_string();
    let update = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| format!("Couldn't check for updates: {e}"))?;
    Ok(UpdateInfo {
        current,
        available: update.as_ref().map(|u| u.version.clone()),
        notes: update.as_ref().and_then(|u| u.body.clone()),
        date: update.as_ref().and_then(|u| u.date.map(|d| d.to_string())),
    })
}

#[tauri::command]
async fn update_install(app: AppHandle, state: State<'_, AppState>) -> CmdResult<bool> {
    run_update(app, state.engine.clone()).await
}

/// Download and install the newest version, if there is one. Bots and PHP workers are
/// stopped first (they're restarted after the update); nginx and databases keep running.
/// On Windows the installer closes Tomahawk and opens the new version.
async fn run_update(app: AppHandle, engine: Arc<Engine>) -> Result<bool, String> {
    use tauri_plugin_updater::UpdaterExt;
    let Some(update) = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| format!("Couldn't check for updates: {e}"))?
    else {
        return Ok(false);
    };
    let version = update.version.clone();
    let _ = app.emit("update-status", json!({ "state": "downloading", "version": version }));
    let progress = app.clone();
    let mut done: u64 = 0;
    let bytes = update
        .download(
            move |chunk, total| {
                done += chunk as u64;
                let _ = progress.emit("update-progress", json!({ "done": done, "total": total }));
            },
            || {},
        )
        .await
        .map_err(|e| format!("Downloading the update failed: {e}"))?;
    let _ = app.emit("update-status", json!({ "state": "installing", "version": version }));
    let e = engine.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || e.prepare_for_update()).await;
    update.install(bytes).map_err(|e| format!("Installing the update failed: {e}"))?;
    app.restart();
}

// ------------------------------------------------------------------ setup

fn root_override_file(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|d| d.join("root.txt"))
}

fn resolve_root(app: &AppHandle) -> PathBuf {
    root_override_file(app)
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|s| PathBuf::from(s.trim()))
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(Layout::default_root)
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn quit(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        if let Some(state) = app.try_state::<AppState>() {
            let _ = state.engine.stop_all();
        }
        app.exit(0);
    });
}

fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Tomahawk", true, None::<&str>)?;
    let start = MenuItem::with_id(app, "start_all", "Start all services", true, None::<&str>)?;
    let stop = MenuItem::with_id(app, "stop_all", "Stop all services", true, None::<&str>)?;
    let sites = MenuItem::with_id(app, "localhost", "Open site list in browser", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "Stop services and quit", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&open, &sep1, &start, &stop, &sites, &sep2, &quit_item])?;

    let mut builder = TrayIconBuilder::with_id("tomahawk")
        .tooltip("Tomahawk")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_main(app),
            "start_all" | "stop_all" => {
                let app = app.clone();
                let start = event.id.as_ref() == "start_all";
                std::thread::spawn(move || {
                    if let Some(state) = app.try_state::<AppState>() {
                        let r = if start { state.engine.start_all() } else { state.engine.stop_all() };
                        if let Err(e) = r {
                            let _ = app.emit("log", json!({ "message": format!("{e:#}") }));
                        }
                    }
                });
            }
            "localhost" => {
                let _ = app.opener().open_url("http://localhost", None::<&str>);
            }
            "quit" => quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let handle = app.handle().clone();
            let root = resolve_root(&handle);
            let engine = Engine::open(&root, Arc::new(TauriSink(handle.clone())))
                .map_err(|e| format!("Tomahawk could not open {}: {e:#}", root.display()))?;
            // Check for a new version shortly after start (release builds only).
            if engine.settings().auto_update && !cfg!(debug_assertions) {
                let (h, e) = (handle.clone(), engine.clone());
                tauri::async_runtime::spawn(async move {
                    let _ = tauri::async_runtime::spawn_blocking(|| std::thread::sleep(std::time::Duration::from_secs(3))).await;
                    if let Err(err) = run_update(h.clone(), e).await {
                        let _ = h.emit("update-status", json!({ "state": "error", "message": err }));
                    }
                });
            }
            if engine.settings().auto_start {
                let e = engine.clone();
                std::thread::spawn(move || {
                    let _ = e.start_all();
                });
            }
            app.manage(AppState { engine });
            build_tray(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window keeps Tomahawk (and your services) running in the tray.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let _ = window.hide();
                api.prevent_close();
            }
        })
        .invoke_handler(tauri::generate_handler![
            overview,
            components,
            available,
            install,
            install_from,
            uninstall,
            quick_setup,
            get_settings,
            save_settings,
            sites,
            create_site,
            delete_site,
            update_site,
            site_setup_commands,
            git_status,
            git_pull,
            git_fetch,
            git_branches,
            git_checkout,
            git_pull_all,
            git_version,
            start_service,
            stop_service,
            restart_service,
            start_all,
            stop_all,
            trust_ca,
            sync_hosts,
            regenerate,
            dns_enable,
            site_db,
            site_db_create,
            site_db_drop,
            site_log,
            tailscale_overview,
            site_share,
            tomacraft_enable,
            craft_servers,
            craft_versions,
            craft_create,
            craft_import_folder,
            craft_import_mrpack,
            craft_import_modrinth,
            craft_import_pack,
            craft_start,
            craft_stop,
            craft_restart,
            craft_kill,
            craft_console,
            craft_send,
            craft_accept_eula,
            craft_clear_error,
            craft_update,
            craft_properties,
            craft_set_properties,
            craft_change_version,
            craft_remove,
            craft_jars,
            craft_players,
            craft_player,
            craft_backups,
            craft_backup,
            craft_restore,
            craft_backup_delete,
            craft_addons,
            craft_addon_search,
            craft_addon_install,
            craft_addon_remove,
            craft_addon_toggle,
            craft_modpacks,
            craft_set_bridge,
            craft_java,
            craft_java_remove,
            site_error_counts,
            dns_disable,
            dns_test,
            reset_php_ini,
            edit_php_ini,
            open_terminal,
            log_files,
            log_tail,
            open_path,
            open_url,
            pick_folder,
            app_info,
            set_root,
            restart_app,
            bots,
            bot_create,
            bot_import_folder,
            bot_import_git,
            bot_import_file,
            bot_export,
            bot_remove,
            bot_update,
            bot_manifest,
            bot_save_manifest,
            bot_code,
            bot_save_code,
            bot_set_token,
            bot_clear_token,
            bot_identity,
            bot_set_identity,
            bot_start,
            bot_stop,
            bot_restart,
            pick_file,
            update_check,
            update_install,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Tomahawk");
}
