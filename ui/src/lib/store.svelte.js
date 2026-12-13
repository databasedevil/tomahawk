// Shared app state: polled overview, sites, components, install progress, toasts.
import { api, on } from "./api.js";

export const app = $state({
  view: "dashboard",
  overview: null,
  sites: [],
  components: [],
  settings: null,
  installs: {}, // "php:8.4.15" -> { stage, done, total, error }
  busy: {}, // service id / action key -> true
  toasts: [],
  history: {}, // service id -> [cpu samples]
  systemHistory: [],
  update: null, // { state, version, done, total, message }
});

const HISTORY = 40;
let toastId = 0;

export function toast(message, kind = "info", ms = 4500) {
  const id = ++toastId;
  app.toasts.push({ id, message, kind });
  if (ms) setTimeout(() => dismiss(id), ms);
}
export function dismiss(id) {
  app.toasts = app.toasts.filter((t) => t.id !== id);
}

/** Run an action with a busy flag and error toast. */
export async function act(key, fn, success) {
  app.busy[key] = true;
  try {
    const r = await fn();
    if (success) toast(typeof success === "function" ? success(r) : success, "ok");
    return r;
  } catch (e) {
    toast(String(e), "error", 9000);
    throw e;
  } finally {
    delete app.busy[key];
    refreshAll();
  }
}

export async function refreshOverview() {
  try {
    const o = await api.overview();
    app.overview = o;
    for (const s of o.services) {
      const h = (app.history[s.id] ||= []);
      h.push(s.cpu);
      if (h.length > HISTORY) h.shift();
    }
    app.systemHistory.push(o.system.cpu);
    if (app.systemHistory.length > HISTORY) app.systemHistory.shift();
  } catch (e) {
    console.error(e);
  }
}

export async function refreshAll() {
  const [sites, components, settings] = await Promise.all([api.sites(), api.components(), api.getSettings()]).catch((e) => {
    toast(String(e), "error");
    return [app.sites, app.components, app.settings];
  });
  app.sites = sites;
  app.components = components;
  app.settings = settings;
  await refreshOverview();
}

let started = false;
export function startPolling() {
  if (started) return;
  started = true;
  refreshAll();
  setInterval(() => {
    if (document.visibilityState === "visible") refreshOverview();
  }, 2000);
  on("changed", () => refreshAll());
  on("install-progress", (p) => {
    const key = `${p.kind}:${p.version}`;
    if (p.stage === "done") {
      delete app.installs[key];
    } else if (p.stage === "failed") {
      delete app.installs[key];
      toast(`Installing ${p.kind} ${p.version} failed: ${p.error}`, "error", 10000);
    } else {
      app.installs[key] = { ...(app.installs[key] || {}), ...p };
    }
  });
  on("log", (p) => toast(p.message, "info", 7000));
  on("update-status", (p) => {
    if (p.state === "error") {
      app.update = null;
      toast(p.message, "error", 9000);
    } else app.update = { ...(app.update || {}), ...p };
  });
  on("update-progress", (p) => (app.update = { ...(app.update || {}), ...p }));
  on("hosts-out-of-sync", () => refreshOverview());
}
