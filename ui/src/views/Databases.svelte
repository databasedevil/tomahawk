<script>
  import { app, act } from "../lib/store.svelte.js";
  import { api } from "../lib/api.js";
  import Icon from "../components/Icon.svelte";
  import Toggle from "../components/Toggle.svelte";

  const engines = [
    { id: "postgres", label: "PostgreSQL", user: "postgres", note: "Recommended for new projects." },
    { id: "mariadb", label: "MariaDB", user: "root", note: "For legacy MySQL-style projects." },
    { id: "mysql", label: "MySQL", user: "root", note: "For projects that need Oracle MySQL specifically." },
  ];

  const s = $derived(app.settings);
  const comp = (k) => app.components.find((c) => c.kind === k);
  const svc = (id) => app.overview?.services.find((x) => x.id === id);

  async function save(mutate, msg) {
    const next = structuredClone($state.snapshot(app.settings));
    mutate(next);
    await act("db-settings", () => api.saveSettings(next), msg);
  }

  async function toggleTool(tool, on) {
    const installed = comp(tool)?.installed.length;
    if (on && !installed) {
      const list = await act(`tool-${tool}`, () => api.available(tool));
      if (!list?.length) return;
      await act(`tool-${tool}`, () => api.install(tool, list[0].version), `${comp(tool).label} ${list[0].version} installed`);
    }
    await save((n) => (n[tool] = on), on ? `${comp(tool).label} is on at ${tool}.${s.tld}` : `${comp(tool).label} turned off`);
  }
</script>

<div class="page">
  <div class="page-head">
    <div>
      <h1>Databases</h1>
      <p>PostgreSQL is the primary database. MariaDB and MySQL are available for legacy projects and stay off unless you enable them.</p>
    </div>
  </div>

  {#if s}
    <div class="engines">
      {#each engines as e}
        {@const c = comp(e.id)}
        {@const st = svc(e.id)}
        {@const cfg = s.databases[e.id] ?? { enabled: false, port: 0 }}
        <div class="card engine" class:primary={s.primary_db === e.id}>
          <div class="row head">
            <span class="dot" class:on={st?.running}></span>
            <h3>{e.label}</h3>
            {#if s.primary_db === e.id}<span class="pill accent">Primary</span>{/if}
            <span class="spacer"></span>
            {#if st?.installed}
              {#if app.busy[e.id]}
                <span class="spin faint"><Icon name="refresh" size={16} /></span>
              {:else if st.running}
                <button class="btn sm" onclick={() => act(e.id, () => api.stop(e.id), `${e.label} stopped`)}><Icon name="stop" size={13} /> Stop</button>
              {:else}
                <button class="btn sm" onclick={() => act(e.id, () => api.start(e.id), `${e.label} started`)}><Icon name="play" size={13} /> Start</button>
              {/if}
            {/if}
          </div>
          <p class="faint note">{e.note}</p>

          {#if !c?.installed.length}
            <div class="notinstalled">
              <span class="muted">Not installed.</span>
              <button class="btn sm" onclick={() => (app.view = "components")}><Icon name="download" size={13} /> Install from Components</button>
            </div>
          {:else}
            <div class="grid">
              <label class="field">Version
                <select value={cfg.version ?? c.active ?? ""} onchange={(ev) => save((n) => (n.databases[e.id].version = ev.currentTarget.value), `${e.label} ${ev.currentTarget.value} selected; restart it to switch`)}>
                  {#each c.installed as v}<option value={v}>{v}</option>{/each}
                </select>
              </label>
              <label class="field">Port
                <input type="number" min="1024" max="65535" value={cfg.port}
                  onchange={(ev) => save((n) => (n.databases[e.id].port = +ev.currentTarget.value), `${e.label} port saved; restart it to apply`)} />
              </label>
            </div>
            <div class="row line">
              <span>Start with “Start all”</span><span class="spacer"></span>
              <Toggle checked={cfg.enabled} label="Start {e.label} with Start all" onchange={(v) => save((n) => (n.databases[e.id].enabled = v))} />
            </div>
            {#if s.primary_db !== e.id}
              <div class="row line">
                <span>Primary database</span><span class="spacer"></span>
                <button class="btn sm ghost" onclick={() => save((n) => { n.primary_db = e.id; n.databases[e.id].enabled = true; }, `${e.label} is now the primary database`)}>Make primary</button>
              </div>
            {/if}
            <div class="conn selectable">
              <div><span class="faint">Host</span><code>127.0.0.1</code></div>
              <div><span class="faint">Port</span><code>{cfg.port}</code></div>
              <div><span class="faint">User</span><code>{e.user}</code></div>
              <div><span class="faint">Password</span><code class="faint">(none)</code></div>
            </div>
          {/if}
        </div>
      {/each}
    </div>

    <div class="section-title">Admin tools</div>
    <div class="tools">
      <div class="card tool">
        <div class="row"><b>Adminer</b><span class="pill">PostgreSQL · MariaDB · MySQL</span><span class="spacer"></span>
          <Toggle checked={s.adminer} label="Adminer" disabled={app.busy["tool-adminer"]} onchange={(v) => toggleTool("adminer", v)} /></div>
        <p class="faint">A single-file database manager that works with all three engines. Served at
          {#if s.adminer}<button class="link" onclick={() => api.openUrl(`${s.https_default ? "https" : "http"}://adminer.${s.tld}`)}>adminer.{s.tld}</button>{:else}adminer.{s.tld}{/if} while the web server runs.</p>
      </div>
      <div class="card tool">
        <div class="row"><b>phpMyAdmin</b><span class="pill">MariaDB · MySQL</span><span class="spacer"></span>
          <Toggle checked={s.phpmyadmin} label="phpMyAdmin" disabled={app.busy["tool-phpmyadmin"]} onchange={(v) => toggleTool("phpmyadmin", v)} /></div>
        <p class="faint">The classic MySQL-family manager. It can't manage PostgreSQL; use Adminer for that. Served at
          {#if s.phpmyadmin}<button class="link" onclick={() => api.openUrl(`${s.https_default ? "https" : "http"}://phpmyadmin.${s.tld}`)}>phpmyadmin.{s.tld}</button>{:else}phpmyadmin.{s.tld}{/if}.</p>
      </div>
    </div>
    <p class="faint small">Both tools are off by default and only listen on this computer. Database users have no password, which is fine for local development but never for a server.</p>
  {/if}
</div>

<style>
  .engines { display: grid; grid-template-columns: repeat(auto-fill, minmax(320px, 1fr)); gap: 12px; }
  .engine { padding: 16px 18px; display: grid; gap: 12px; align-content: start; }
  .engine.primary { border-color: color-mix(in srgb, var(--accent) 40%, var(--line)); }
  .head h3 { margin: 0; font-size: 16px; }
  .note { margin: -6px 0 0; font-size: 13px; }
  .notinstalled { display: flex; gap: 10px; white-space: nowrap; align-items: center; justify-content: space-between; padding: 10px 12px; border-radius: 8px; background: var(--bg); border: 1px dashed var(--line-strong); }
  .grid { display: grid; grid-template-columns: 1fr 110px; gap: 10px; }
  .line { font-size: 13px; color: var(--text-2); min-height: 28px; }
  .conn { display: grid; grid-template-columns: 1fr 1fr; gap: 6px 14px; padding: 10px 12px; border-radius: 8px; background: var(--bg); border: 1px solid var(--line); }
  .conn div { display: flex; justify-content: space-between; font-size: 12.5px; }
  .tools { display: grid; grid-template-columns: repeat(auto-fill, minmax(380px, 1fr)); gap: 12px; }
  .tool { padding: 16px 18px; }
  .tool p { margin: 8px 0 0; font-size: 13px; }
  .link { border: none; background: none; padding: 0; color: var(--accent-2); cursor: pointer; font-size: inherit; }
  .small { font-size: 12.5px; margin-top: 12px; }
</style>
