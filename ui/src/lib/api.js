// Thin wrapper over Tauri commands. Outside the desktop app (plain `npm run dev`
// in a browser) it falls back to demo data so the UI can be worked on anywhere.
import { mock } from "./mock.js";

const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

let tauri = null;
async function core() {
  if (!tauri) {
    const [c, e] = await Promise.all([import("@tauri-apps/api/core"), import("@tauri-apps/api/event")]);
    tauri = { invoke: c.invoke, listen: e.listen };
  }
  return tauri;
}

export async function call(cmd, args = {}) {
  if (!inTauri) return mock(cmd, args);
  const { invoke } = await core();
  return invoke(cmd, args);
}

export async function on(event, handler) {
  if (!inTauri) return () => {};
  const { listen } = await core();
  return listen(event, (e) => handler(e.payload));
}

export const isDemo = !inTauri;

export const api = {
  overview: () => call("overview"),
  components: () => call("components"),
  available: (component) => call("available", { component }),
  install: (component, version) => call("install", { component, version }),
  installFrom: (component, version, url) => call("install_from", { component, version, url }),
  uninstall: (component, version) => call("uninstall", { component, version }),
  quickSetup: () => call("quick_setup"),
  getSettings: () => call("get_settings"),
  saveSettings: (settings) => call("save_settings", { settings }),
  sites: () => call("sites"),
  createSite: (name, gitUrl, branch) => call("create_site", { name, gitUrl: gitUrl || null, branch: branch || null }),
  deleteSite: (name) => call("delete_site", { name }),
  updateSite: (name, site) => call("update_site", { name, site }),
  siteSetupCommands: (name) => call("site_setup_commands", { name }),
  gitStatus: (site) => call("git_status", { site }),
  gitPull: (site) => call("git_pull", { site }),
  gitFetch: (site) => call("git_fetch", { site }),
  gitBranches: (site) => call("git_branches", { site }),
  gitCheckout: (site, branch) => call("git_checkout", { site, branch }),
  gitPullAll: () => call("git_pull_all"),
  gitVersion: () => call("git_version"),
  start: (id) => call("start_service", { id }),
  stop: (id) => call("stop_service", { id }),
  restart: (id) => call("restart_service", { id }),
  startAll: () => call("start_all"),
  stopAll: () => call("stop_all"),
  trustCa: () => call("trust_ca"),
  syncHosts: () => call("sync_hosts"),
  regenerate: () => call("regenerate"),
  dnsEnable: () => call("dns_enable"),
  dnsDisable: () => call("dns_disable"),
  dnsTest: () => call("dns_test"),
  siteDb: (site) => call("site_db", { site }),
  siteDbCreate: (site, engine) => call("site_db_create", { site, engine }),
  siteDbDrop: (site) => call("site_db_drop", { site }),
  siteLog: (site, kind, lines) => call("site_log", { site, kind, lines }),
  siteErrorCounts: () => call("site_error_counts"),
  resetPhpIni: (version) => call("reset_php_ini", { version }),
  editPhpIni: (version) => call("edit_php_ini", { version }),
  openTerminal: (site) => call("open_terminal", { site: site ?? null }),
  logFiles: () => call("log_files"),
  logTail: (name, lines) => call("log_tail", { name, lines }),
  openPath: (path) => call("open_path", { path }),
  openUrl: (url) => call("open_url", { url }),
  pickFolder: () => call("pick_folder"),
  appInfo: () => call("app_info"),
  setRoot: (path) => call("set_root", { path }),
  restartApp: () => call("restart_app"),
  updateCheck: () => call("update_check"),
  updateInstall: () => call("update_install"),
  pickFile: (filterName, extensions) => call("pick_file", { filterName: filterName ?? null, extensions: extensions ?? null }),
  // TomaCord
  bots: () => call("bots"),
  botCreate: (name) => call("bot_create", { name }),
  botImportFolder: (path, name) => call("bot_import_folder", { path, name: name || null }),
  botImportGit: (url, branch, name) => call("bot_import_git", { url, branch: branch || null, name: name || null }),
  botImportFile: (path) => call("bot_import_file", { path }),
  botExport: (id) => call("bot_export", { id }),
  botRemove: (id, deleteFiles) => call("bot_remove", { id, deleteFiles }),
  botUpdate: (id, autoStart, tokenEnv, startCommand) => call("bot_update", { id, autoStart, tokenEnv: tokenEnv || null, startCommand: startCommand || null }),
  botManifest: (id) => call("bot_manifest", { id }),
  botSaveManifest: (id, manifest) => call("bot_save_manifest", { id, manifest }),
  botCode: (id, group, name) => call("bot_code", { id, group, name }),
  botSaveCode: (id, group, name, code) => call("bot_save_code", { id, group, name, code }),
  botSetToken: (id, token) => call("bot_set_token", { id, token }),
  botClearToken: (id) => call("bot_clear_token", { id }),
  botIdentity: (id) => call("bot_identity", { id }),
  botSetIdentity: (id, username, avatarPath) => call("bot_set_identity", { id, username: username || null, avatarPath: avatarPath || null }),
  botStart: (id) => call("bot_start", { id }),
  botStop: (id) => call("bot_stop", { id }),
  botRestart: (id) => call("bot_restart", { id }),

  // Tailscale
  tailscale: () => call("tailscale_overview"),
  siteShare: (site, mode) => call("site_share", { site, mode }),

  // TomaCraft
  tomacraftEnable: (on) => call("tomacraft_enable", { on }),
  craftServers: () => call("craft_servers"),
  craftVersions: (loader) => call("craft_versions", { loader }),
  craftCreate: (req) => call("craft_create", { req }),
  craftImportFolder: (path, name, copy) => call("craft_import_folder", { path, name: name || null, copy }),
  craftImportMrpack: (path, name, eula) => call("craft_import_mrpack", { path, name: name || null, eula }),
  craftImportModrinth: (project, eula) => call("craft_import_modrinth", { project, eula }),
  craftImportPack: (path, name, eula) => call("craft_import_pack", { path, name: name || null, eula }),
  craftStart: (id) => call("craft_start", { id }),
  craftStop: (id) => call("craft_stop", { id }),
  craftRestart: (id) => call("craft_restart", { id }),
  craftKill: (id) => call("craft_kill", { id }),
  craftConsole: (id, after) => call("craft_console", { id, after }),
  craftSend: (id, command) => call("craft_send", { id, command }),
  craftAcceptEula: (id) => call("craft_accept_eula", { id }),
  craftClearError: (id) => call("craft_clear_error", { id }),
  craftUpdate: (id, update) => call("craft_update", { id, update }),
  craftProperties: (id) => call("craft_properties", { id }),
  craftSetProperties: (id, changes) => call("craft_set_properties", { id, changes }),
  craftChangeVersion: (id, version) => call("craft_change_version", { id, version }),
  craftRemove: (id, deleteFiles) => call("craft_remove", { id, deleteFiles }),
  craftJars: (id) => call("craft_jars", { id }),
  craftPlayers: (id) => call("craft_players", { id }),
  craftPlayer: (id, action, name, reason) => call("craft_player", { id, action, name, reason: reason || null }),
  craftBackups: (id) => call("craft_backups", { id }),
  craftBackup: (id) => call("craft_backup", { id }),
  craftRestore: (id, name) => call("craft_restore", { id, name }),
  craftBackupDelete: (id, name) => call("craft_backup_delete", { id, name }),
  craftAddons: (id) => call("craft_addons", { id }),
  craftAddonSearch: (id, query, offset = 0) => call("craft_addon_search", { id, query, offset }),
  craftAddonInstall: (id, project) => call("craft_addon_install", { id, project }),
  craftAddonRemove: (id, file) => call("craft_addon_remove", { id, file }),
  craftAddonToggle: (id, file, enabled) => call("craft_addon_toggle", { id, file, enabled }),
  craftModpacks: (query, offset = 0) => call("craft_modpacks", { query, offset }),
  craftSetBridge: (id, bridge) => call("craft_set_bridge", { id, bridge }),
  craftJava: () => call("craft_java"),
  craftJavaRemove: (major) => call("craft_java_remove", { major }),
};
