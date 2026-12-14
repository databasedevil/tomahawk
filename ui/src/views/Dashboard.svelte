<script>
  import { app, act } from "../lib/store.svelte.js";
  import { api } from "../lib/api.js";
  import { bytes, pct } from "../lib/format.js";
  import Icon from "../components/Icon.svelte";
  import Sparkline from "../components/Sparkline.svelte";
  import Modal from "../components/Modal.svelte";

  // Ask once (per browser profile of the app) to trust the local CA, as soon as
  // the stack is installed. "Later" hides it; the notice below stays available.
  const PROMPT_KEY = "tomahawk.caPromptDismissed";
  let caPromptDismissed = $state((() => { try { return localStorage.getItem(PROMPT_KEY) === "1"; } catch { return false; } })());
  function dismissCaPrompt() {
    caPromptDismissed = true;
    try { localStorage.setItem(PROMPT_KEY, "1"); } catch {}
  }
  async function trustFromPrompt() {
    try {
      await act("ca", api.trustCa, "Certificate trusted. Restart Firefox if it's open; other browsers work right away.");
      dismissCaPrompt();
    } catch {}
  }

  const o = $derived(app.overview);
  const services = $derived(o ? o.services.filter((s) => s.installed && (s.group !== "php" || s.enabled || s.running)) : []);
  const totalCpu = $derived(services.reduce((a, s) => a + s.cpu, 0));
  const totalMem = $derived(services.reduce((a, s) => a + s.memory, 0));
  const groups = $derived.by(() => {
    if (!o) return [];
    const order = [["sites", "Sites"], ["databases", "Databases"], ["components", "Components"], ["other", "Other"]];
    return order
      .map(([g, label]) => {
        const items = o.disk.filter((d) => d.group === g).sort((a, b) => (b.bytes ?? 0) - (a.bytes ?? 0));
        return { label, items, total: items.reduce((a, d) => a + (d.bytes ?? 0), 0) };
      })
      .filter((g) => g.items.length);
  });
  const diskTotal = $derived(groups.reduce((a, g) => a + g.total, 0));
  const diskMax = $derived(Math.max(1, ...(o?.disk.map((d) => d.bytes ?? 0) ?? [1])));

  const missing = { nginx: "Nginx", php: "PHP", database: "a database" };

  function serviceAction(s, what) {
    if (s.group === "craft") {
      const id = s.id.slice(6);
      const fn = { start: api.craftStart, stop: api.craftStop, restart: api.craftRestart }[what];
      act(s.id, () => fn(id), `${s.label} ${what === "stop" ? "is stopping" : what === "start" ? "is starting" : "is restarting"}`).catch(() => {});
      return;
    }
    if (s.group === "bot") {
      const bot = s.id.slice(4);
      const fn = { start: api.botStart, stop: api.botStop, restart: api.botRestart }[what];
      act(s.id, () => fn(bot), `Bot ${bot} ${what === "stop" ? "stopped" : what === "start" ? "started" : "restarted"}`);
      return;
    }
    const id = s.group === "php" ? "nginx" : s.id;
    const fn = { start: api.start, stop: api.stop, restart: api.restart }[what];
    const done = { start: "started", stop: "stopped", restart: "restarted" }[what];
    act(id, () => fn(id), `${s.group === "php" ? "Web server" : s.label.split(" ·")[0]} ${done}`);
  }
</script>

{#if o && !o.needs_setup.length && !o.ca_trusted && !caPromptDismissed}
  <Modal title="Turn on trusted HTTPS" onclose={dismissCaPrompt}>
    <p class="muted" style="margin:0">Tomahawk serves your sites over HTTPS with a certificate authority created on this computer.
      Trust it once and every <b>.{app.settings?.tld}</b> site opens without security warnings in Edge, Chrome and Firefox.</p>
    <p class="faint" style="margin:0;font-size:13px">Windows will ask you to confirm. The certificate is added for your user account only,
      and its private key never leaves <span class="mono">{o.root}\etc\tls</span>. Firefox picks it up after a restart.</p>
    {#snippet footer()}
      <button class="btn ghost" onclick={dismissCaPrompt}>Later</button>
      <button class="btn primary" disabled={app.busy.ca} onclick={trustFromPrompt}><Icon name="lock" size={14} /> Trust certificate</button>
    {/snippet}
  </Modal>
{/if}

<div class="page">
  <div class="page-head">
    <div>
      <h1>Dashboard</h1>
      <p>{o ? `Tomahawk folder: ${o.root}` : "Loading…"}</p>
    </div>
    <div class="spacer"></div>
    <button class="btn" onclick={() => api.openUrl("http://localhost")}><Icon name="external" size={15} /> Site list</button>
    <button class="btn" onclick={() => api.openTerminal()}><Icon name="terminal" size={15} /> Terminal</button>
    <button class="btn" onclick={() => app.settings && api.openPath(app.settings.www_dir)}><Icon name="folder" size={15} /> Web root</button>
  </div>

  {#if o && o.needs_setup.length}
    <div class="card setup">
      <div>
        <h2>Let's set up your stack</h2>
        <p class="muted">
          Missing: {o.needs_setup.map((n) => missing[n] || n).join(", ")}. One click installs Nginx (stable), the newest PHP,
          PostgreSQL, Node.js LTS and Composer from their official download sites, plus MinGit if Git isn't installed.
        </p>
      </div>
      <div class="row">
        <button class="btn primary" disabled={app.busy.setup} onclick={() => act("setup", api.quickSetup, "Stack installed. Press Start all to begin.")}>
          {#if app.busy.setup}<span class="spin"><Icon name="refresh" size={15} /></span> Installing…{:else}<Icon name="download" size={15} /> Install recommended stack{/if}
        </button>
        <button class="btn ghost" onclick={() => (app.view = "components")}>Choose versions myself</button>
      </div>
      {#if Object.keys(app.installs).length}
        <div class="installs">
          {#each Object.values(app.installs) as p}
            <div class="inst"><span>{p.kind} {p.version}</span><span class="faint">{p.stage === "configure" ? "configuring" : p.total ? pct((p.done / p.total) * 100) : bytes(p.done)}</span></div>
          {/each}
        </div>
      {/if}
    </div>
  {/if}

  {#if o && !o.needs_setup.length && (!o.hosts_in_sync || !o.ca_trusted)}
    <div class="notices">
      {#if !o.hosts_in_sync}
        <div class="notice">
          <Icon name="alert" size={16} />
          <span>Some site addresses aren't in the Windows hosts file yet, so <b>.{app.settings?.tld}</b> links may not open.</span>
          <button class="btn sm" onclick={() => act("hosts", api.syncHosts, "Hosts file updated")}>Update (needs admin)</button>
          <button class="btn sm ghost" title="Tomahawk answers .{app.settings?.tld} names itself; one admin prompt, then none" onclick={() => act("dns", api.dnsEnable, (m) => m)}>Stop these prompts</button>
        </div>
      {/if}
      {#if !o.ca_trusted}
        <div class="notice">
          <Icon name="lock" size={16} />
          <span>Trust Tomahawk's local certificate authority so HTTPS sites open without browser warnings.</span>
          <button class="btn sm" onclick={() => act("ca", api.trustCa, "Certificate authority trusted")}>Trust certificate</button>
        </div>
      {/if}
    </div>
  {/if}

  <div class="section-title row">
    <span>Services</span><span class="spacer"></span>
    <span class="totals">Tomahawk stack: <b>{pct(totalCpu)}</b> CPU · <b>{bytes(totalMem)}</b> RAM</span>
  </div>

  <div class="services">
    {#each services as s (s.id)}
      {@const busy = app.busy[s.group === "php" ? "nginx" : s.id]}
      <div class="card svc" class:running={s.running}>
        <div class="svc-top">
          <span class="dot" class:on={s.running} class:off-enabled={!s.running && s.enabled && s.group === "db"}></span>
          <div class="svc-name">
            <b>{s.label}</b>
            <span class="faint">{s.version ?? "not installed"}{s.ports.length ? ` · ${s.group === "php" ? `${s.ports.length} workers` : "port " + s.ports.join(", ")}` : ""}</span>
          </div>
          <div class="spacer"></div>
          {#if s.group !== "php"}
            {#if busy}
              <span class="spin faint"><Icon name="refresh" size={16} /></span>
            {:else if s.running}
              <button class="icon-btn" title="Restart" onclick={() => serviceAction(s, "restart")}><Icon name="restart" size={16} /></button>
              <button class="icon-btn" title="Stop" onclick={() => serviceAction(s, "stop")}><Icon name="stop" size={15} /></button>
            {:else}
              <button class="icon-btn start" title="Start" onclick={() => serviceAction(s, "start")}><Icon name="play" size={15} /></button>
            {/if}
          {/if}
        </div>
        <div class="metrics">
          <div><span class="faint">CPU</span><b>{s.running ? pct(s.cpu) : "–"}</b></div>
          <div><span class="faint">RAM</span><b>{s.running ? bytes(s.memory) : "–"}</b></div>
          <div><span class="faint">Proc</span><b>{s.running ? s.processes : "–"}</b></div>
          <Sparkline values={app.history[s.id] || []} max={5} />
        </div>
        {#if s.hint}<div class="hint selectable">{s.hint}</div>{/if}
      </div>
    {/each}
  </div>

  <div class="section-title row"><span>Disk usage</span><span class="spacer"></span><span class="totals"><b>{bytes(diskTotal)}</b> total</span></div>
  <div class="disk">
    {#each groups as g}
      <div class="card disk-group">
        <div class="row dg-head"><b>{g.label}</b><span class="spacer"></span><span class="faint">{bytes(g.total)}</span></div>
        {#each g.items as d}
          <div class="drow">
            <span class="dlabel" title={d.label}>{d.label}</span>
            <span class="dbar"><i style="width:{((d.bytes ?? 0) / diskMax) * 100}%"></i></span>
            <span class="dval">{d.bytes == null ? "measuring…" : bytes(d.bytes)}</span>
          </div>
        {/each}
      </div>
    {/each}
  </div>
</div>

<style>
  .setup { padding: 22px 24px; display: grid; gap: 14px; margin-bottom: 8px; border-color: color-mix(in srgb, var(--accent) 45%, var(--line));
    background: linear-gradient(135deg, color-mix(in srgb, var(--accent) 10%, var(--bg-2)), var(--bg-2) 60%); }
  .setup h2 { margin: 0 0 4px; font-size: 18px; }
  .setup p { margin: 0; max-width: 720px; }
  .installs { display: grid; gap: 4px; font-size: 13px; }
  .inst { display: flex; justify-content: space-between; max-width: 340px; }
  .notices { display: grid; gap: 8px; }
  .notice { display: flex; align-items: center; gap: 10px; padding: 10px 12px 10px 14px; border-radius: 10px; background: color-mix(in srgb, var(--warn) 8%, var(--bg-2));
    border: 1px solid color-mix(in srgb, var(--warn) 30%, var(--line)); color: var(--text-2); }
  .notice :global(svg) { color: var(--warn); flex: none; }
  .notice span { flex: 1; }
  .totals { text-transform: none; letter-spacing: 0; font-weight: 400; font-size: 12.5px; }
  .totals b { color: var(--text-2); }
  .services { display: grid; grid-template-columns: repeat(auto-fill, minmax(290px, 1fr)); gap: 12px; }
  .svc { padding: 14px 14px 12px 16px; display: grid; gap: 12px; }
  .svc.running { border-color: #2a3140; }
  .svc-top { display: flex; align-items: center; gap: 11px; min-height: 30px; }
  .svc-name { display: grid; line-height: 1.3; }
  .svc-name span { font-size: 12.5px; }
  .start { color: var(--ok) !important; }
  .metrics { display: grid; grid-template-columns: auto auto auto 1fr; gap: 18px; align-items: end; }
  .metrics div { display: grid; font-size: 12px; }
  .metrics b { font-size: 15px; font-weight: 600; font-variant-numeric: tabular-nums; }
  .metrics :global(.spark) { justify-self: end; }
  .hint { font-size: 12px; color: var(--text-3); border-top: 1px solid var(--line); padding-top: 9px; }
  .disk { display: grid; grid-template-columns: repeat(auto-fill, minmax(340px, 1fr)); gap: 12px; }
  .disk-group { padding: 14px 16px; display: grid; gap: 8px; align-content: start; }
  .dg-head { margin-bottom: 2px; }
  .drow { display: grid; grid-template-columns: 130px 1fr 78px; gap: 10px; align-items: center; font-size: 13px; }
  .dlabel { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text-2); }
  .dbar { height: 6px; border-radius: 3px; background: var(--bg-3); overflow: hidden; }
  .dbar i { display: block; height: 100%; border-radius: 3px; background: linear-gradient(90deg, var(--accent), var(--accent-2)); transition: width .4s; }
  .dval { text-align: right; color: var(--text-3); font-variant-numeric: tabular-nums; font-size: 12.5px; }
</style>
