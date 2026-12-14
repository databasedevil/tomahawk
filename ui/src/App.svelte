<script>
  import { onMount } from "svelte";
  import { app, startPolling, act, dismiss } from "./lib/store.svelte.js";
  import { api, isDemo } from "./lib/api.js";
  import { bytes, pct } from "./lib/format.js";
  import Icon from "./components/Icon.svelte";
  import Dashboard from "./views/Dashboard.svelte";
  import Sites from "./views/Sites.svelte";
  import Databases from "./views/Databases.svelte";
  import Components from "./views/Components.svelte";
  import Logs from "./views/Logs.svelte";
  import TomaCord from "./views/TomaCord.svelte";
  import TomaCraft from "./views/TomaCraft.svelte";
  import SettingsView from "./views/Settings.svelte";

  onMount(startPolling);

  const nav = $derived([
    ["dashboard", "Dashboard", "dashboard"],
    ["sites", "Sites", "sites"],
    ["databases", "Databases", "database"],
    ["tomacord", "TomaCord", "bot"],
    ...(app.settings?.tomacraft ? [["tomacraft", "TomaCraft", "cube"]] : []),
    ["components", "Components", "box"],
    ["logs", "Logs", "logs"],
    ["settings", "Settings", "settings"],
  ]);
  const craftRunning = $derived(o?.services.filter((s) => s.group === "craft" && s.running).length ?? 0);

  const o = $derived(app.overview);
  const anyRunning = $derived(o?.services.some((s) => s.running && s.group !== "php"));
  const installing = $derived(Object.keys(app.installs).length);
</script>

<div class="shell">
  <aside>
    <div class="brand">
      <svg viewBox="0 0 32 32" width="26" height="26" aria-hidden="true">
        <rect width="32" height="32" rx="8" fill="#1d2129" />
        <path d="M9 25 L20 9" stroke="#c9ced8" stroke-width="2.4" stroke-linecap="round" />
        <path d="M17 7 C21 6 25 8 26 12 C23 12.5 20.5 12 18.5 10.5 Z" fill="#ff6a3d" />
      </svg>
      <span>Tomahawk</span>
      {#if isDemo}<span class="pill" title="Running in a browser with demo data">demo</span>{/if}
    </div>

    <nav>
      {#each nav as [id, label, icon]}
        <button class:active={app.view === id} onclick={() => (app.view = id)}>
          <Icon name={icon} /> <span>{label}</span>
          {#if id === "components" && installing}<span class="badge">{installing}</span>{/if}
          {#if id === "sites" && app.sites.length}<span class="count">{app.sites.length}</span>{/if}
          {#if id === "tomacraft" && craftRunning}<span class="count live">{craftRunning} on</span>{/if}
        </button>
      {/each}
    </nav>

    <div class="spacer"></div>

    {#if o}
      <div class="sys">
        <div class="sys-row"><span>CPU</span><b>{pct(o.system.cpu)}</b></div>
        <div class="bar"><i style="width:{Math.min(o.system.cpu, 100)}%"></i></div>
        <div class="sys-row"><span>Memory</span><b>{bytes(o.system.memory_used)} / {bytes(o.system.memory_total)}</b></div>
        <div class="bar"><i style="width:{(o.system.memory_used / o.system.memory_total) * 100}%"></i></div>
      </div>
    {/if}

    {#if anyRunning}
      <button class="btn power" disabled={app.busy.all} onclick={() => act("all", api.stopAll, "All services stopped")}>
        <Icon name="stop" size={14} /> Stop all
      </button>
    {:else}
      <button class="btn primary power" disabled={app.busy.all || !o || o.needs_setup.length > 0}
        onclick={() => act("all", api.startAll, "Services started")}>
        <Icon name="play" size={14} /> Start all
      </button>
    {/if}
  </aside>

  <main>
    {#if app.view === "dashboard"}<Dashboard />
    {:else if app.view === "sites"}<Sites />
    {:else if app.view === "databases"}<Databases />
    {:else if app.view === "components"}<Components />
    {:else if app.view === "tomacord"}<TomaCord />
    {:else if app.view === "tomacraft"}<TomaCraft />
    {:else if app.view === "logs"}<Logs />
    {:else if app.view === "settings"}<SettingsView />{/if}
  </main>
</div>

{#if app.update}
  <div class="updating" role="status">
    <div class="card">
      <b>{app.update.state === "installing" ? "Installing" : "Downloading"} Tomahawk {app.update.version}…</b>
      <div class="ubar"><i style="width:{app.update.state === 'installing' ? 100 : app.update.total ? (app.update.done / app.update.total) * 100 : 10}%"></i></div>
      <span class="faint">Tomahawk will reopen by itself. Your sites and databases keep running.</span>
    </div>
  </div>
{/if}

<div class="toasts" aria-live="polite">
  {#each app.toasts as t (t.id)}
    <div class="toast {t.kind}">
      <span class="msg">{t.message}</span>
      <button class="icon-btn" onclick={() => dismiss(t.id)} aria-label="Dismiss"><Icon name="x" size={14} /></button>
    </div>
  {/each}
</div>

<style>
  .shell { display: grid; grid-template-columns: 224px 1fr; grid-template-rows: minmax(0, 1fr); height: 100%; }
  aside { background: #0b0d10; border-right: 1px solid var(--line); display: flex; flex-direction: column; padding: 16px 12px; gap: 6px; }
  .brand { display: flex; align-items: center; gap: 10px; padding: 4px 8px 18px; font-weight: 700; font-size: 16px; letter-spacing: -.01em; }
  nav { display: grid; gap: 2px; }
  nav button { display: flex; align-items: center; gap: 11px; height: 36px; padding: 0 10px; border-radius: 8px; border: none; background: none;
    color: var(--text-2); cursor: pointer; text-align: left; }
  nav button:hover { background: var(--bg-2); color: var(--text); }
  nav button.active { background: var(--bg-3); color: var(--text); }
  nav button.active :global(svg) { color: var(--accent); }
  nav span { flex: 1; }
  .badge { flex: none !important; min-width: 18px; height: 18px; border-radius: 9px; background: var(--accent); color: #fff; font-size: 11px; display: grid; place-items: center; padding: 0 5px; }
  .count { flex: none !important; font-size: 12px; color: var(--text-3); }
  .count.live { color: var(--ok); }
  .sys { padding: 12px 10px; border-radius: 10px; background: var(--bg-2); border: 1px solid var(--line); display: grid; gap: 5px; margin-bottom: 8px; font-size: 12px; }
  .sys-row { display: flex; justify-content: space-between; color: var(--text-3); }
  .sys-row b { color: var(--text-2); font-weight: 600; }
  .bar { height: 4px; border-radius: 2px; background: var(--bg-3); overflow: hidden; margin-bottom: 4px; }
  .bar i { display: block; height: 100%; background: var(--accent); border-radius: 2px; transition: width .4s; }
  .power { justify-content: center; height: 38px; }
  main { min-width: 0; min-height: 0; overflow: hidden; }
  .toasts { position: fixed; right: 18px; bottom: 18px; display: grid; gap: 8px; z-index: 100; width: 380px; }
  .toast { display: flex; gap: 8px; align-items: flex-start; padding: 11px 8px 11px 14px; border-radius: 10px; background: var(--bg-3); border: 1px solid var(--line-strong);
    box-shadow: 0 10px 30px rgba(0,0,0,.4); border-left: 3px solid var(--text-3); animation: rise .18s ease-out; }
  .toast.ok { border-left-color: var(--ok); }
  .toast.error { border-left-color: var(--err); }
  .msg { flex: 1; white-space: pre-wrap; user-select: text; padding-top: 4px; }
  @keyframes rise { from { transform: translateY(8px); opacity: 0; } }
  .updating { position: fixed; inset: 0; background: rgba(5,6,9,.65); display: grid; place-items: center; z-index: 200; }
  .updating .card { width: 380px; padding: 22px; display: grid; gap: 12px; }
  .ubar { height: 6px; border-radius: 3px; background: var(--bg-3); overflow: hidden; }
  .ubar i { display: block; height: 100%; background: var(--accent); transition: width .3s; }
</style>
