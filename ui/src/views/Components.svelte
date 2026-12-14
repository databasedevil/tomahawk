<script>
  import { app, act, toast } from "../lib/store.svelte.js";
  import { api } from "../lib/api.js";
  import { bytes, pct } from "../lib/format.js";
  import Icon from "../components/Icon.svelte";
  import Modal from "../components/Modal.svelte";

  const blurbs = {
    nginx: "Web server. Every site gets its own server block with pretty links and HTTPS.",
    php: "Install several versions side by side and pick one per site.",
    postgres: "Primary database. Each major version keeps its own data folder.",
    mariadb: "MySQL-compatible database for legacy projects.",
    mysql: "Oracle MySQL for projects that need it specifically.",
    node: "Node.js and npm for front-end builds. Available in Tomahawk terminals.",
    composer: "PHP dependency manager, run with your default PHP.",
    git: "MinGit, used when Git for Windows isn't installed.",
    adminer: "Database manager for all three engines (off by default).",
    phpmyadmin: "MariaDB/MySQL manager (off by default).",
  };
  // Where "default version" is stored in settings.
  const defaultKey = { nginx: "nginx_version", php: "php_default", node: "node_version" };
  const groups = [
    ["Web server & languages", ["nginx", "php", "node", "composer"]],
    ["Databases", ["postgres", "mariadb", "mysql"]],
    ["Tools", ["git", "adminer", "phpmyadmin"]],
  ];

  let picker = $state(null); // { kind, label, releases, loading, error, custom }
  const byKind = $derived(Object.fromEntries(app.components.map((c) => [c.kind, c])));
  const progressFor = (kind) => Object.values(app.installs).filter((p) => p.kind === kind);

  async function openPicker(c) {
    picker = { kind: c.kind, label: c.label, releases: [], loading: true, error: null, custom: { version: "", url: "" }, showCustom: false };
    try {
      picker.releases = await api.available(c.kind);
    } catch (e) {
      picker.error = String(e);
    }
    picker.loading = false;
  }

  function install(kind, version) {
    act(`install-${kind}-${version}`, () => api.install(kind, version), `${byKind[kind].label} ${version} installed`).catch(() => {});
  }
  function installCustom() {
    const { version, url } = picker.custom;
    const kind = picker.kind;
    act(`install-${kind}-${version}`, () => api.installFrom(kind, version, url), `${byKind[kind].label} ${version} installed`).catch(() => {});
    picker = null;
  }
  async function makeDefault(kind, version) {
    const next = structuredClone($state.snapshot(app.settings));
    if (defaultKey[kind]) next[defaultKey[kind]] = version;
    else if (next.databases[kind]) next.databases[kind].version = version;
    await act(`default-${kind}`, () => api.saveSettings(next), `${byKind[kind].label} ${version} is now the default`);
  }
  let javas = $state([]);
  $effect(() => {
    if (app.settings?.tomacraft) api.craftJava().then((j) => (javas = j)).catch(() => {});
  });
  async function setCraft(on) {
    await act("tomacraft", () => api.tomacraftEnable(on), on ? "TomaCraft is on. Find it in the sidebar." : "TomaCraft is hidden; your servers are kept.");
    if (on) app.view = "tomacraft";
  }
  async function removeJava(major) {
    await act(`java-${major}`, () => api.craftJavaRemove(major), `Java ${major} removed`).catch(() => {});
    javas = await api.craftJava().catch(() => javas);
  }

  async function remove(kind, version) {
    if (!confirm(`Remove ${byKind[kind].label} ${version}? Database data folders are kept.`)) return;
    await act(`rm-${kind}-${version}`, () => api.uninstall(kind, version), `${byKind[kind].label} ${version} removed`);
  }
</script>

<div class="page">
  <div class="page-head">
    <div>
      <h1>Components</h1>
      <p>Downloaded on demand from each project's official site{app.settings?.catalog_url ? " or your in-house catalog" : ""}. Checksums are verified when the source publishes them.</p>
    </div>
  </div>

  {#each groups as [title, kinds]}
    <div class="section-title">{title}</div>
    <div class="grid">
      {#each kinds as k}
        {@const c = byKind[k]}
        {#if c}
          <div class="card comp">
            <div class="row"><h3>{c.label}</h3><span class="spacer"></span>
              <button class="btn sm" onclick={() => openPicker(c)}><Icon name={c.installed.length ? "plus" : "download"} size={13} /> {c.installed.length ? (c.multi_version ? "Add version" : "Change") : "Install"}</button>
            </div>
            <p class="faint blurb">{blurbs[k]}</p>
            {#each progressFor(k) as p}
              <div class="progress">
                <div class="row"><span>Installing {p.version}</span><span class="spacer"></span>
                  <span class="faint">{p.stage === "configure" ? "configuring…" : p.total ? `${bytes(p.done)} of ${bytes(p.total)}` : bytes(p.done)}</span></div>
                <div class="pbar"><i style="width:{p.total ? (p.done / p.total) * 100 : p.stage === 'configure' ? 100 : 15}%"></i></div>
              </div>
            {/each}
            {#if c.installed.length}
              <div class="versions">
                {#each c.installed as v}
                  <div class="ver" class:active={c.active === v}>
                    <span class="mono">{v}</span>
                    {#if c.active === v}<span class="pill accent">{k === "php" || k === "node" ? "default" : "in use"}</span>
                    {:else if c.installed.length > 1 && (defaultKey[k] || ["postgres", "mariadb", "mysql"].includes(k))}
                      <button class="btn sm ghost" onclick={() => makeDefault(k, v)}>Use</button>{/if}
                    <span class="spacer"></span>
                    {#if k === "php"}
                      <button class="icon-btn" title="Edit php.ini" onclick={() => api.editPhpIni(v).catch((e) => toast(String(e), "error"))}><Icon name="settings" size={15} /></button>
                    {/if}
                    <button class="icon-btn" title="Remove" disabled={app.busy[`rm-${k}-${v}`]} onclick={() => remove(k, v)}><Icon name="trash" size={15} /></button>
                  </div>
                {/each}
              </div>
            {:else if !progressFor(k).length}
              <span class="faint none">Not installed</span>
            {/if}
          </div>
        {/if}
      {/each}
    </div>
  {/each}

  <div class="section-title">Extras</div>
  <div class="grid">
    <div class="card comp">
      <div class="row"><h3>TomaCraft</h3><span class="pill">Minecraft servers</span><span class="spacer"></span>
        <button class="btn sm" class:primary={!app.settings?.tomacraft} disabled={app.busy.tomacraft} onclick={() => setCraft(!app.settings?.tomacraft)}>
          {app.settings?.tomacraft ? "Turn off" : "Turn on"}</button></div>
      <p class="faint blurb">Create, import and run Java (Vanilla, Paper, Purpur, Fabric, Forge, NeoForge) and Bedrock servers, with backups, a Modrinth browser, a player panel and a Discord relay through TomaCord.</p>
      {#if app.settings?.tomacraft}
        <div class="versions">
          {#each javas as [major, v]}
            <div class="ver"><span class="mono">Java {major}</span><span class="faint small">{v}</span><span class="spacer"></span>
              <button class="icon-btn" title="Remove" disabled={app.busy[`java-${major}`]} onclick={() => removeJava(major)}><Icon name="trash" size={15} /></button></div>
          {:else}<span class="faint none">Java is downloaded (Eclipse Temurin) the first time a server needs it.</span>{/each}
        </div>
      {/if}
    </div>
  </div>
</div>

{#if picker}
  <Modal title="Install {picker.label}" onclose={() => (picker = null)} width={520}>
    {#if picker.loading}
      <div class="row faint"><span class="spin"><Icon name="refresh" size={15} /></span> Checking available versions…</div>
    {:else if picker.error}
      <p class="err">Couldn't load the version list: {picker.error}</p>
    {:else}
      <div class="releases">
        {#each picker.releases as r}
          {@const have = byKind[picker.kind]?.installed.includes(r.version)}
          {@const busy = app.busy[`install-${picker.kind}-${r.version}`]}
          <div class="rel">
            <span class="mono">{r.version}</span>
            {#if r.channel}<span class="pill" class:accent={/LTS|Stable|Latest/.test(r.channel)}>{r.channel}</span>{/if}
            {#if r.sha256}<span class="faint small" title="sha256 verified after download"><Icon name="check" size={12} /> checksum</span>{/if}
            <span class="spacer"></span>
            {#if have}<span class="pill ok">Installed</span>
            {:else}
              <button class="btn sm" disabled={busy} onclick={() => install(picker.kind, r.version)}>
                {#if busy}<span class="spin"><Icon name="refresh" size={13} /></span> Installing{:else}<Icon name="download" size={13} /> Install{/if}
              </button>
            {/if}
          </div>
        {/each}
      </div>
    {/if}
    <button class="btn ghost sm custom-toggle" onclick={() => (picker.showCustom = !picker.showCustom)}>
      {picker.showCustom ? "Hide" : "Install a different version from a URL or file…"}
    </button>
    {#if picker.showCustom}
      <div class="custom">
        <label class="field">Version<input bind:value={picker.custom.version} placeholder="e.g. 8.1.31" /></label>
        <label class="field">Download URL or local path
          <input bind:value={picker.custom.url} placeholder="https://… .zip or \\server\share\file.zip" />
          <small>Use the same kind of Windows x64 zip the official site provides{picker.kind === "php" ? " (NTS build)" : ""}.</small></label>
        <div class="row"><span class="spacer"></span>
          <button class="btn primary sm" disabled={!picker.custom.version || !picker.custom.url} onclick={installCustom}>Install</button></div>
      </div>
    {/if}
  </Modal>
{/if}

<style>
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(330px, 1fr)); gap: 12px; }
  .comp { padding: 16px 18px; display: grid; gap: 10px; align-content: start; }
  .comp h3 { margin: 0; font-size: 15px; }
  .blurb { margin: -4px 0 0; font-size: 13px; }
  .versions { display: grid; gap: 4px; }
  .ver { display: flex; align-items: center; gap: 8px; padding: 4px 4px 4px 10px; border-radius: 8px; background: var(--bg); border: 1px solid var(--line); min-height: 38px; }
  .ver.active { border-color: color-mix(in srgb, var(--accent) 30%, var(--line)); }
  .none { font-size: 13px; }
  .progress { display: grid; gap: 6px; font-size: 13px; }
  .pbar { height: 5px; border-radius: 3px; background: var(--bg-3); overflow: hidden; }
  .pbar i { display: block; height: 100%; background: var(--accent); transition: width .3s; }
  .releases { display: grid; gap: 4px; max-height: 340px; overflow: auto; }
  .rel { display: flex; align-items: center; gap: 8px; padding: 6px 6px 6px 12px; border-radius: 8px; border: 1px solid var(--line); background: var(--bg); }
  .small { font-size: 12px; display: inline-flex; align-items: center; gap: 3px; }
  .err { color: var(--err); margin: 0; }
  .custom-toggle { justify-self: start; }
  .custom { display: grid; gap: 10px; padding: 12px; border-radius: 10px; border: 1px dashed var(--line-strong); }
</style>
