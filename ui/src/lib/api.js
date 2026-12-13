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
};
