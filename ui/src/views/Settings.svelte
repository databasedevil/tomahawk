<script>
  import { onMount } from "svelte";
  import { app, act, toast } from "../lib/store.svelte.js";
  import { api } from "../lib/api.js";
  import Icon from "../components/Icon.svelte";
  import Toggle from "../components/Toggle.svelte";

  let draft = $state(null);
  let info = $state(null);
  let gitVersion = $state("");
  let newRoot = $state("");
  let upd = $state(null); // result of a check
  let ts = $state(null);
  const loadTs = async () => (ts = await api.tailscale().catch(() => null));
  async function unshare(site) {
    await act(`unshare-${site}`, () => api.siteShare(site, "off"), `Stopped sharing ${site}`).catch(() => {});
    loadTs();
  }
  async function checkUpdates() {
    upd = await act("updcheck", api.updateCheck);
    if (upd && !upd.available) toast(`Tomahawk ${upd.current} is the latest version`, "ok");
  }
  async function installUpdate() {
    await act("updinstall", api.updateInstall).catch(() => {});
  }

  onMount(loadTs);
  onMount(async () => {
    draft = structuredClone($state.snapshot(app.settings));
    info = await api.appInfo();
    newRoot = info?.root ?? "";
    gitVersion = await api.gitVersion().catch(() => "not found");
  });

  const dirty = $derived(draft && JSON.stringify(draft) !== JSON.stringify(app.settings));

  async function save() {
    await act("settings", () => api.saveSettings($state.snapshot(draft)), "Settings saved");
    draft = structuredClone($state.snapshot(app.settings));
  }
  async function pickWww() {
    const p = await api.pickFolder();
    if (p) draft.www_dir = p;
  }
  async function pickRoot() {
    const p = await api.pickFolder();
    if (p) newRoot = p;
  }
  async function applyRoot() {
    await api.setRoot(newRoot);
    toast("Tomahawk folder changed. Restarting…", "ok");
    setTimeout(() => api.restartApp(), 800);
  }
</script>

<div class="page">
  <div class="page-head">
    <div><h1>Settings</h1><p>Tomahawk {info?.version ?? ""} · by DigitalSerpent</p></div>
    <div class="spacer"></div>
    {#if dirty}<button class="btn ghost" onclick={() => (draft = structuredClone($state.snapshot(app.settings)))}>Discard</button>{/if}
    <button class="btn primary" disabled={!dirty || app.busy.settings} onclick={save}>Save changes</button>
  </div>

  {#if draft}
    <div class="section-title">Sites</div>
    <div class="card panel">
      <div class="set">
        <div><b>Web root</b><p class="faint">Each sub-folder becomes a site.</p></div>
        <div class="row ctl"><input bind:value={draft.www_dir} /><button class="btn" onclick={pickWww}><Icon name="folder" size={14} /> Browse</button></div>
      </div>
      <div class="set">
        <div><b>Domain suffix</b><p class="faint">Sites open at <code>name.{draft.tld}</code>. <code>.test</code> is reserved for local use and is the safe choice.</p></div>
        <div class="row ctl short"><span class="faint">.</span><input bind:value={draft.tld} /></div>
      </div>
      <div class="set">
        <div><b>HTTPS by default</b><p class="faint">New and existing sites use HTTPS unless set otherwise per site. HTTP redirects to HTTPS.</p></div>
        <Toggle checked={draft.https_default} label="HTTPS by default" onchange={(v) => (draft.https_default = v)} />
      </div>
      <div class="set">
        <div><b>Ports</b><p class="faint">Change these if IIS or another server already uses 80/443.</p></div>
        <div class="row ctl short">
          <label class="field">HTTP<input type="number" bind:value={draft.http_port} /></label>
          <label class="field">HTTPS<input type="number" bind:value={draft.https_port} /></label>
        </div>
      </div>
      <div class="set stack">
        <div><b>Path-mode host names</b>
          <p class="faint">Off unless you add a name. Each one serves every site at <code>http(s)://name/&lt;folder&gt;/</code>, like XAMPP's <code>localhost/&lt;folder&gt;</code>, with the same deny rules, rewrites, headers and PHP settings as the site's <code>.{draft.tld}</code> address.</p>
          <p class="warnline"><Icon name="alert" size={13} /> Every site in the web root becomes reachable under that one name, from any device that can reach this PC on it. Only use names on networks you trust, such as your LAN or tailnet.</p></div>
        <div class="hosts">
          {#each draft.path_hosts ?? [] as h, idx}
            <div class="hostrow">
              <input class="mono" bind:value={h.hostname} placeholder="e.g. mypc.tailnet-name.ts.net" aria-label="Host name" />
              <label class="row proxy" title="On when another program terminates HTTPS and forwards plain HTTP here (tailscale serve, a reverse proxy). PHP is then told the request is HTTPS.">
                <Toggle checked={h.behind_https_proxy} label="Behind HTTPS proxy" onchange={(v) => (h.behind_https_proxy = v)} /> Behind HTTPS proxy</label>
              <button class="icon-btn" title="Remove" onclick={() => draft.path_hosts.splice(idx, 1)}><Icon name="x" size={14} /></button>
            </div>
          {/each}
          <button class="btn sm add" onclick={() => (draft.path_hosts = [...(draft.path_hosts ?? []), { hostname: "", behind_https_proxy: false }])}><Icon name="plus" size={13} /> Add host name</button>
          {#if draft.path_hosts?.some((h) => h.behind_https_proxy)}
            <small class="faint">Behind a proxy: point it at <code>http://127.0.0.1:{draft.http_port}</code>, e.g. <code>tailscale serve --bg {draft.http_port}</code>.</small>
          {:else if draft.path_hosts?.length}
            <small class="faint">Without a proxy, Tomahawk serves the name on port {draft.http_port}, and on {draft.https_port} with a certificate from its own authority.</small>
          {/if}
        </div>
      </div>
    </div>

    <div class="section-title">PHP</div>
    <div class="card panel">
      <div class="set">
        <div><b>Workers per PHP version</b><p class="faint">php-cgi handles one request at a time on Windows, so Tomahawk runs several. Raise this if pages queue up.</p></div>
        <div class="ctl short"><input type="number" min="1" max="16" bind:value={draft.php_workers} /></div>
      </div>
    </div>

    <div class="section-title">System integration</div>
    <div class="card panel">
      <div class="set">
        <div><b>Trusted HTTPS certificates</b><p class="faint">Adds Tomahawk's local certificate authority to your Windows user certificates (one confirmation prompt). Chrome and Edge use it; Firefox may need <code>security.enterprise_roots.enabled</code>.</p></div>
        {#if app.settings.ca_trusted}<span class="pill ok"><Icon name="check" size={12} /> Trusted</span>
        {:else}<button class="btn" onclick={() => act("ca", api.trustCa, "Certificate authority trusted")}>Trust certificate</button>{/if}
      </div>
      <div class="set">
        {#if app.settings.dns_server}
          <div><b>Site names: Tomahawk's name server</b><p class="faint">Windows asks Tomahawk for every <code>.{app.settings.tld}</code> name, so new sites work right away with no administrator prompts. Other names aren't affected.</p></div>
          <div class="row">
            <button class="btn" disabled={app.busy.dns} onclick={() => act("dns", api.dnsTest, (m) => m)}>Test</button>
            <button class="btn ghost" disabled={app.busy.dns} onclick={() => act("dns", api.dnsDisable, "Back to the hosts file")}>Use hosts file</button>
          </div>
        {:else}
          <div><b>Site names: hosts file</b><p class="faint">Each new site is added to the Windows hosts file, which needs an administrator prompt. Switch to Tomahawk's own name server to stop those prompts (one prompt to switch).</p></div>
          <div class="row">
            {#if !app.overview?.hosts_in_sync}<button class="btn" onclick={() => act("hosts", api.syncHosts, "Hosts file updated")}>Update now</button>{/if}
            <button class="btn primary" disabled={app.busy.dns} onclick={() => act("dns", api.dnsEnable, (m) => m)}>Stop the prompts</button>
          </div>
        {/if}
      </div>
      <div class="set">
        <div><b>Add tools to PATH</b><p class="faint">Makes <code>php</code>, <code>composer</code>, <code>node</code>, <code>npm</code> (and MinGit's <code>git</code>) available in any terminal, using your default versions. Open terminals must be restarted.</p></div>
        <Toggle checked={draft.path_integration} label="Add tools to PATH" onchange={(v) => (draft.path_integration = v)} />
      </div>
      <div class="set">
        <div><b>Start services when Tomahawk opens</b><p class="faint">Closing the window keeps Tomahawk in the system tray; use the tray menu to quit.</p></div>
        <Toggle checked={draft.auto_start} label="Start services automatically" onchange={(v) => (draft.auto_start = v)} />
      </div>
      <div class="set">
        <div><b>Git</b><p class="faint">Currently using: <span class="mono">{gitVersion}</span>. Git for Windows is preferred because its Credential Manager handles private repositories.</p></div>
        <div class="row"><span class="faint small">Prefer installed Git</span><Toggle checked={draft.prefer_system_git} label="Prefer installed Git" onchange={(v) => (draft.prefer_system_git = v)} /></div>
      </div>
    </div>

    <div class="section-title">Tailscale</div>
    <div class="card panel">
      <div class="set">
        {#if !ts}
          <div><b>Tailscale</b><p class="faint">Checking…</p></div>
        {:else if ts.status.state === "not_installed"}
          <div><b>Tailscale isn't installed</b><p class="faint">With the Tailscale app, any site can be opened from your other devices at this PC's Tailscale name over HTTPS, or given a public link with Funnel. Share a site from its settings on the Sites page.</p></div>
          <button class="btn" onclick={() => api.openUrl("https://tailscale.com/download/windows")}><Icon name="external" size={14} /> Get Tailscale</button>
        {:else if ts.status.state === "running"}
          <div><b>Connected as <span class="mono">{ts.status.dns_name ?? ts.status.ips[0]}</span></b>
            <p class="faint">{ts.status.tailnet ? `Tailnet ${ts.status.tailnet}. ` : ""}{ts.status.https ? "HTTPS certificates are on." : "HTTPS certificates aren't on yet; Tailscale asks the first time a site is shared."} {ts.status.funnel ? "Funnel (public links) is allowed." : "Funnel is turned on the first time a site is made public."}{ts.status.version ? ` Tailscale ${ts.status.version}.` : ""}</p></div>
          <button class="btn ghost" onclick={loadTs}>Refresh</button>
        {:else}
          <div><b>Tailscale is {ts.status.state === "needs_login" ? "signed out" : ts.status.state === "stopped" ? "disconnected" : "not ready"}</b>
            <p class="faint">{ts.status.detail ?? "Connect it from the Tailscale icon in the taskbar."}</p></div>
          <div class="row">{#if ts.status.login_url}<button class="btn" onclick={() => api.openUrl(ts.status.login_url)}>Sign in</button>{/if}<button class="btn ghost" onclick={loadTs}>Check again</button></div>
        {/if}
      </div>
      {#each ts?.shares ?? [] as sh}
        <div class="set">
          <div><b>{sh.site}</b> <span class="pill" class:accent={sh.public}>{sh.public ? "Public" : "Tailnet"}</span>
            <p class="faint mono">{sh.url ?? `port ${sh.port}`}</p></div>
          <div class="row">{#if sh.url}<button class="btn ghost" onclick={() => api.openUrl(sh.url)}><Icon name="external" size={14} /> Open</button>{/if}
            <button class="btn" disabled={app.busy[`unshare-${sh.site}`]} onclick={() => unshare(sh.site)}>Stop sharing</button></div>
        </div>
      {/each}
    </div>

    <div class="section-title">Updates</div>
    <div class="card panel">
      <div class="set">
        <div><b>Update automatically</b><p class="faint">When Tomahawk starts, it checks for a new version and installs it. Sites and databases keep running while it reopens; bots and PHP workers restart by themselves.</p></div>
        <Toggle checked={draft.auto_update} label="Update automatically" onchange={(v) => (draft.auto_update = v)} />
      </div>
      <div class="set">
        <div><b>Tomahawk {info?.version ?? ""}</b>
          <p class="faint">{#if upd?.available}Version {upd.available} is available{upd.notes ? `: ${upd.notes}` : "."}{:else if upd}You have the latest version.{:else}Updates are signed and downloaded from DigitalSerpent's release page.{/if}</p></div>
        {#if upd?.available}
          <button class="btn primary" disabled={app.busy.updinstall} onclick={installUpdate}><Icon name="download" size={14} /> Install {upd.available}</button>
        {:else}
          <button class="btn" disabled={app.busy.updcheck} onclick={checkUpdates}><Icon name="refresh" size={14} /> {app.busy.updcheck ? "Checking…" : "Check for updates"}</button>
        {/if}
      </div>
    </div>

    <div class="section-title">Advanced</div>
    <div class="card panel">
      <div class="set">
        <div><b>In-house download catalog</b><p class="faint">Optional URL of a <code>catalog.json</code> listing your own mirrors. Entries there replace the official sources for those components.</p></div>
        <div class="ctl"><input placeholder="https://intranet.example/tomahawk/catalog.json" value={draft.catalog_url ?? ""} oninput={(e) => (draft.catalog_url = e.currentTarget.value || null)} /></div>
      </div>
      <div class="set">
        <div><b>Tomahawk folder</b><p class="faint">Where components, data, configs and logs live. Changing it restarts Tomahawk with an empty folder; move files yourself if you want to keep them.</p></div>
        <div class="row ctl"><input bind:value={newRoot} /><button class="btn" onclick={pickRoot}><Icon name="folder" size={14} /></button>
          <button class="btn" disabled={!newRoot || newRoot === info?.root} onclick={applyRoot}>Apply</button></div>
      </div>
    </div>
    <p class="about faint">Tomahawk is made by <b>DigitalSerpent</b>. The servers it runs (Nginx, PHP, PostgreSQL, MariaDB, MySQL, Node.js) are downloaded from their own projects under their own licenses.</p>
  {/if}
</div>

<style>
  .panel { padding: 4px 18px; }
  .set { display: grid; grid-template-columns: 1fr auto; gap: 24px; align-items: center; padding: 14px 0; border-bottom: 1px solid var(--line); }
  .set:last-child { border-bottom: none; }
  .set p { margin: 2px 0 0; font-size: 13px; max-width: 560px; }
  .set.stack { grid-template-columns: 1fr; gap: 12px; }
  .warnline { color: var(--warn) !important; display: flex; gap: 6px; align-items: flex-start; }
  .warnline :global(svg) { flex: none; margin-top: 2px; }
  .hosts { display: grid; gap: 8px; }
  .hostrow { display: grid; grid-template-columns: minmax(0, 1fr) auto auto; gap: 12px; align-items: center; }
  .proxy { gap: 8px; font-size: 13px; color: var(--text-2); white-space: nowrap; }
  .hosts .add { justify-self: start; }
  .ctl { width: 420px; }
  .ctl.short { width: 220px; }
  .small { font-size: 12.5px; }
  .about { font-size: 12.5px; margin: 22px 0 0; text-align: center; }
  .field { display: grid; gap: 3px; font-size: 12px; color: var(--text-3); }
</style>
