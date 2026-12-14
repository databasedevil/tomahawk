<script>
  import { onMount } from "svelte";
  import { app, act, toast } from "../lib/store.svelte.js";
  import { api } from "../lib/api.js";
  import { minor } from "../lib/format.js";
  import Icon from "../components/Icon.svelte";
  import Toggle from "../components/Toggle.svelte";
  import Modal from "../components/Modal.svelte";

  let git = $state({}); // site -> status | { error }
  let filter = $state("");
  let showNew = $state(false);
  let newSite = $state({ name: "", gitUrl: "", branch: "" });
  let editing = $state(null); // site being configured
  let branches = $state([]);
  let pulled = $state(null); // { site, commands }
  let errors = $state({}); // site -> PHP errors today
  let logView = $state(null); // { site, kind, text }
  let db = $state(null); // credentials of the site being edited
  let dbEngine = $state("postgres");
  let showPass = $state(false);
  let dropAsk = $state("");
  let dropOpen = $state(false);
  let ts = $state(null); // Tailscale status + shares
  let share = $state(null); // { mode, url, approval, note, confirmPublic }

  async function loadTs() {
    ts = await api.tailscale().catch(() => null);
  }
  const shareOf = (name) => ts?.shares.find((x) => x.site === name);
  async function setShare(mode) {
    if (mode === "public" && !share.confirmPublic) {
      share.confirmPublic = true;
      return;
    }
    share.confirmPublic = false;
    const r = await act("share", () => api.siteShare(editing.site.name, mode),
      mode === "off" ? "Stopped sharing" : mode === "public" ? "Shared publicly" : "Shared on your tailnet").catch(() => null);
    if (r) {
      share = { mode, url: r.url, approval: r.approval_url, note: r.note, confirmPublic: false };
      if (r.approval_url) share.mode = mode;
    }
    loadTs();
  }

  async function loadErrors() {
    errors = await api.siteErrorCounts().catch(() => ({}));
  }
  async function openLogs(site, kind = "php") {
    logView = { site, kind, text: "Loading…" };
    await loadLog();
  }
  async function loadLog() {
    if (!logView) return;
    const text = await api.siteLog(logView.site.name, logView.kind, 400).catch((e) => String(e));
    logView.text = text || (logView.kind === "php" ? "No PHP errors logged." : "Nothing logged yet.");
  }
  async function copy(text, what) {
    try {
      await navigator.clipboard.writeText(text);
      toast(`${what} copied`, "ok", 2000);
    } catch {
      toast("Couldn't copy to the clipboard", "error");
    }
  }
  async function createDb() {
    db = await act("db", () => api.siteDbCreate(editing.site.name, dbEngine), (c) => `Database ${c.name} created`);
    showPass = true;
  }
  async function dropDb() {
    await act("db", () => api.siteDbDrop(editing.site.name), "Database deleted");
    db = null;
    dropOpen = false;
  }

  const phpVersions = $derived(app.components.find((c) => c.kind === "php")?.installed ?? []);
  const shown = $derived(app.sites.filter((s) => !filter || s.name.includes(filter.toLowerCase()) || s.framework.toLowerCase().includes(filter.toLowerCase())));
  const gitSites = $derived(app.sites.filter((s) => s.is_git));

  async function loadGit(name) {
    try {
      git[name] = await api.gitStatus(name);
    } catch (e) {
      git[name] = { error: String(e) };
    }
  }
  onMount(() => {
    gitSites.forEach((s) => loadGit(s.name));
    loadErrors();
    loadTs();
    const t = setInterval(loadErrors, 15000);
    return () => clearInterval(t);
  });

  async function setPhp(site, version) {
    const ov = { ...(app.settings.sites[site.name] || {}), php: version || null };
    await act(`php-${site.name}`, () => api.updateSite(site.name, ov), `${site.domain} now runs PHP ${version ? minor(version) : "default"}`);
  }
  async function setParked(site, parked) {
    const ov = { ...(app.settings.sites[site.name] || {}), parked };
    await act(`park-${site.name}`, () => api.updateSite(site.name, ov), parked ? `${site.domain} is parked: nothing is served and no code runs` : `${site.domain} is live again`);
  }
  async function setHttps(site, on) {
    const ov = { ...(app.settings.sites[site.name] || {}), https: on };
    await act(`https-${site.name}`, () => api.updateSite(site.name, ov));
  }
  async function pull(site) {
    const out = await act(`pull-${site.name}`, () => api.gitPull(site.name), (m) => `${site.name}: ${m.split("\n")[0]}`);
    loadGit(site.name);
    if (out && !out.startsWith("Already")) {
      const commands = await api.siteSetupCommands(site.name);
      if (commands.length) pulled = { site, commands };
    }
  }
  async function pullAll() {
    const results = await act("pull-all", api.gitPullAll);
    const failed = results.filter((r) => !r.ok);
    toast(failed.length ? `${failed.length} of ${results.length} sites could not be pulled:\n${failed.map((f) => `${f.site}: ${f.message}`).join("\n")}` : `Pulled ${results.length} sites`, failed.length ? "error" : "ok", 8000);
    gitSites.forEach((s) => loadGit(s.name));
  }
  async function fetchSite(site) {
    await act(`pull-${site.name}`, () => api.gitFetch(site.name), `Fetched ${site.name}`);
    loadGit(site.name);
  }
  async function create() {
    const s = await act("create", () => api.createSite(newSite.name, newSite.gitUrl, newSite.branch), (s) => `Created ${s.domain}`);
    showNew = false;
    if (s.is_git) {
      loadGit(s.name);
      const commands = await api.siteSetupCommands(s.name);
      if (commands.length) pulled = { site: s, commands };
    }
    newSite = { name: "", gitUrl: "", branch: "" };
  }
  async function openSettings(site) {
    const ov = app.settings.sites[site.name] || {};
    editing = {
      site,
      docroot: ov.docroot ?? "",
      branch: git[site.name]?.branch ?? "",
      streaming: !!ov.streaming,
      allow: (ov.allow_dirs || []).join(", "),
    };
    branches = site.is_git ? await api.gitBranches(site.name).catch(() => []) : [];
    db = await api.siteDb(site.name).catch(() => null);
    showPass = false;
    dropOpen = false;
    const sh = shareOf(site.name);
    share = { mode: sh ? (sh.public ? "public" : "tailnet") : "off", url: sh?.url ?? null, approval: null, note: null, confirmPublic: false };
    loadTs();
    dbEngine = app.settings.primary_db || "postgres";
  }
  async function saveSettings() {
    const { site, docroot, branch, streaming, allow } = editing;
    const ov = {
      ...(app.settings.sites[site.name] || {}),
      docroot: docroot.trim() || null,
      streaming: streaming || null,
      allow_dirs: allow.split(/[\s,]+/).map((d) => d.replace(/^\/+|\/+$/g, "")).filter(Boolean),
    };
    await act(`cfg-${site.name}`, () => api.updateSite(site.name, ov));
    if (site.is_git && branch && branch !== git[site.name]?.branch) {
      await act(`cfg-${site.name}`, () => api.gitCheckout(site.name, branch), `${site.name} switched to ${branch}`);
      loadGit(site.name);
    }
    editing = null;
  }
  async function remove(site) {
    if (!confirm(`Move ${site.name} to the Recycle Bin? Its database (if any) is not touched.`)) return;
    await act(`cfg-${site.name}`, () => api.deleteSite(site.name), `${site.name} moved to the Recycle Bin`);
    editing = null;
  }
</script>

<div class="page">
  <div class="page-head">
    <div>
      <h1>Sites</h1>
      <p>Every folder in <span class="mono selectable">{app.settings?.www_dir}</span> is a site at <b>folder.{app.settings?.tld}</b>, with pretty links built in.</p>
    </div>
    <div class="spacer"></div>
    {#if gitSites.length > 1}
      <button class="btn" disabled={app.busy["pull-all"]} onclick={pullAll}><Icon name="pull" size={15} /> Pull all ({gitSites.length})</button>
    {/if}
    <button class="btn" disabled={app.busy.regen} title="Rewrite every site's Nginx config, test it and reload"
      onclick={() => act("regen", api.regenerate, (m) => m)}><Icon name="refresh" size={15} /> Regenerate configs</button>
    <button class="btn primary" onclick={() => (showNew = true)}><Icon name="plus" size={15} /> New site</button>
  </div>

  {#if app.sites.length > 6}
    <input class="search" placeholder="Filter sites…" bind:value={filter} />
  {/if}

  {#if !app.sites.length}
    <div class="card empty">
      <h3>No sites yet</h3>
      <p class="muted">Create a blank PHP site, clone a Git repository, or drop a project folder into the web root.</p>
      <div class="row"><button class="btn primary" onclick={() => (showNew = true)}><Icon name="plus" size={15} /> New site</button>
        <button class="btn" onclick={() => api.openPath(app.settings.www_dir)}><Icon name="folder" size={15} /> Open web root</button></div>
    </div>
  {/if}

  <div class="list">
    {#each shown as site (site.name)}
      {@const g = git[site.name]}
      <div class="card site" class:parked={site.parked}>
        <div class="main">
          <div class="title row">
            <b>{site.name}</b>
            {#if site.parked}<span class="pill warn">Parked</span>{:else}<span class="pill">{site.framework}</span>{/if}
            {#if errors[site.name]}<button class="pill err" title="PHP fatal errors today" onclick={() => openLogs(site, "php")}>{errors[site.name]} PHP error{errors[site.name] === 1 ? "" : "s"} today</button>{/if}
            {#if site.https}<span class="pill ok" title="HTTPS"><Icon name="lock" size={11} /> HTTPS</span>{/if}
            {#if shareOf(site.name)}{@const sh = shareOf(site.name)}
              <button class="pill share" class:public={sh.public} title={sh.url ? `Open ${sh.url}` : "Shared through Tailscale"} onclick={() => sh.url && api.openUrl(sh.url)}>
                <Icon name="globe" size={11} /> {sh.public ? "Public" : "Tailnet"}</button>{/if}
          </div>
          <button class="link" onclick={() => api.openUrl(site.url)}>{site.url} <Icon name="external" size={12} /></button>
          <span class="faint path mono selectable" title={site.docroot}>{site.docroot}</span>
        </div>

        <div class="col php">
          <span class="faint lbl">PHP</span>
          {#if site.uses_php}
            <select value={site.php_is_default ? "" : site.php} disabled={site.parked || !phpVersions.length || app.busy[`php-${site.name}`]}
              onchange={(e) => setPhp(site, e.currentTarget.value)}>
              <option value="">Default{app.settings?.php_default ? ` (${minor(app.settings.php_default)})` : ""}</option>
              {#each phpVersions as v}<option value={v}>PHP {v}</option>{/each}
            </select>
          {:else}
            <span class="faint static">Static site</span>
          {/if}
        </div>

        <div class="col https">
          <span class="faint lbl">HTTPS</span>
          <Toggle checked={site.https} label="HTTPS for {site.name}" disabled={site.parked || app.busy[`https-${site.name}`]} onchange={(v) => setHttps(site, v)} />
        </div>

        <div class="col gitcol">
          <span class="faint lbl">Git</span>
          {#if !site.is_git}
            <span class="faint">Not a repository</span>
          {:else if !g}
            <span class="faint">Checking…</span>
          {:else if g.error}
            <span class="faint" title={g.error}>Unavailable</span>
          {:else}
            <div class="gitline">
              <span class="row branch"><Icon name="branch" size={13} /> {g.branch ?? "detached"}</span>
              {#if g.behind}<span class="pill accent">{g.behind} behind</span>{/if}
              {#if g.ahead}<span class="pill">{g.ahead} ahead</span>{/if}
              {#if g.changes}<span class="pill warn" title="Uncommitted changes">{g.changes} changed</span>{/if}
              {#if !g.behind && !g.ahead && !g.changes}<span class="pill ok">up to date</span>{/if}
            </div>
            {#if g.last_commit}<span class="faint commit" title={g.last_commit}>{g.last_commit} · {g.last_commit_when}</span>{/if}
          {/if}
        </div>

        <div class="actions">
          {#if site.is_git}
            <button class="btn sm" disabled={app.busy[`pull-${site.name}`]} onclick={() => pull(site)} title="git pull (fast-forward only)">
              {#if app.busy[`pull-${site.name}`]}<span class="spin"><Icon name="refresh" size={14} /></span>{:else}<Icon name="pull" size={14} />{/if} Pull
            </button>
            <button class="icon-btn" title="Fetch (check for updates)" onclick={() => fetchSite(site)}><Icon name="refresh" size={15} /></button>
          {/if}
          <button class="icon-btn park" class:on={site.parked} disabled={app.busy[`park-${site.name}`]}
            title={site.parked ? "Unpark: serve this site again" : "Park: serve nothing and run no code"} onclick={() => setParked(site, !site.parked)}>
            <Icon name={site.parked ? "play" : "stop"} size={15} /></button>
          <button class="icon-btn" title="Logs: PHP errors, server errors and requests" onclick={() => openLogs(site)}><Icon name="logs" size={16} /></button>
          <button class="icon-btn" title="Open folder" onclick={() => api.openPath(site.path)}><Icon name="folder" size={16} /></button>
          <button class="icon-btn" title="Terminal with this site's PHP, Node and Composer" onclick={() => api.openTerminal(site.name).catch((e) => toast(String(e), "error"))}><Icon name="terminal" size={16} /></button>
          <button class="icon-btn" title="Site settings" onclick={() => openSettings(site)}><Icon name="settings" size={16} /></button>
        </div>
      </div>
    {/each}
  </div>
</div>

{#if showNew}
  <Modal title="New site" onclose={() => (showNew = false)}>
    <label class="field">Name
      <input bind:value={newSite.name} placeholder="my-project" />
      <small>Becomes <b>{(newSite.name || "my-project").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "")}.{app.settings?.tld}</b></small>
    </label>
    <label class="field">Git repository <span class="faint">(optional)</span>
      <input bind:value={newSite.gitUrl} placeholder="https://github.com/acme/project.git" />
      <small>Leave empty for a blank PHP site. Private repos use your Git credentials (Git Credential Manager or SSH keys).</small>
    </label>
    {#if newSite.gitUrl}
      <label class="field">Branch <span class="faint">(optional)</span><input bind:value={newSite.branch} placeholder="default branch" /></label>
    {/if}
    {#snippet footer()}
      <button class="btn ghost" onclick={() => (showNew = false)}>Cancel</button>
      <button class="btn primary" disabled={!newSite.name.trim() || app.busy.create} onclick={create}>
        {#if app.busy.create}<span class="spin"><Icon name="refresh" size={14} /></span> {newSite.gitUrl ? "Cloning…" : "Creating…"}{:else}Create site{/if}
      </button>
    {/snippet}
  </Modal>
{/if}

{#if editing}
  <Modal title="{editing.site.name} settings" onclose={() => (editing = null)}>
    <label class="field">Web root folder
      <input bind:value={editing.docroot} placeholder={editing.site.docroot_auto ? `auto: ${editing.site.docroot.slice(editing.site.path.length + 1) || "(site folder)"}` : ""} />
      <small>Sub-folder Nginx serves, e.g. <code>public</code>. Leave empty to detect it automatically.</small>
    </label>
    {#if editing.site.uses_php}
      <div class="row toggle-row">
        <div><b>Stream PHP output</b><br /><small class="faint">For chat or live-progress endpoints: replies reach the browser as PHP flushes them. Turns on by itself when the site's PHP sends text/event-stream.</small></div>
        <span class="spacer"></span>
        <Toggle checked={editing.streaming} label="Stream PHP output" onchange={(v) => (editing.streaming = v)} />
      </div>
    {/if}
    <label class="field">Allowed folders <span class="faint">(optional)</span>
      <input bind:value={editing.allow} placeholder="e.g. tools, data" />
      <small>Blocked by default: the folders data, lib, tools, jobs, tmp, sessions, config, quarantine, logs and vendor, and scripts whose name starts with _ (like _test.php). List any folder this site really serves files from, or <code>_</code> to allow underscore scripts. Rules from the site's .htaccess files still apply.</small>
    </label>
    {#if editing.site.is_git && branches.length}
      <label class="field">Branch
        <select bind:value={editing.branch}>{#each branches as b}<option value={b}>{b}</option>{/each}</select>
        <small>Switching branches keeps uncommitted changes when Git can; otherwise it refuses and nothing changes.</small>
      </label>
    {/if}
    <div class="dbbox">
      <div class="row"><b>Share with Tailscale</b><span class="spacer"></span>
        {#if ts?.status.state === "running"}<span class="faint small">{ts.status.dns_name}</span>{/if}</div>
      {#if !ts}
        <small class="faint">Checking Tailscale…</small>
      {:else if ts.status.state === "not_installed"}
        <small class="faint">Install the Tailscale app to open this site from your other devices, or give it a public link.</small>
        <div class="row"><button class="btn sm" onclick={() => api.openUrl("https://tailscale.com/download/windows")}><Icon name="external" size={13} /> Get Tailscale</button></div>
      {:else if ts.status.state !== "running"}
        <small class="faint">{ts.status.state === "needs_login" ? "Sign in to Tailscale first." : ts.status.state === "stopped" ? "Tailscale is disconnected. Connect it from its taskbar icon." : ts.status.detail || "Tailscale isn't ready."}</small>
        <div class="row">{#if ts.status.login_url}<button class="btn sm" onclick={() => api.openUrl(ts.status.login_url)}>Sign in</button>{/if}<button class="btn sm ghost" onclick={loadTs}>Check again</button></div>
      {:else if share}
        <div class="seg">
          {#each [["off", "Off"], ["tailnet", "My tailnet"], ["public", "Public"]] as [m, label]}
            <button class:active={share.mode === m} disabled={app.busy.share} onclick={() => share.mode !== m && setShare(m)}>{label}</button>
          {/each}
        </div>
        {#if share.confirmPublic}
          <div class="dropask">
            <small><b>Anyone with the link</b> will be able to open this site from the internet, through Tailscale Funnel. Tomahawk's deny rules still apply, but check the site has nothing private in it.</small>
            <div class="row"><button class="btn sm primary" onclick={() => setShare("public")}>Make it public</button>
              <button class="btn sm ghost" onclick={() => (share.confirmPublic = false)}>Cancel</button></div>
          </div>
        {/if}
        {#if share.approval}
          <div class="dropask">
            <small>Tailscale needs {share.mode === "public" ? "Funnel" : "HTTPS certificates"} turned on for your tailnet first. Open the link, approve it, then try again.</small>
            <div class="row"><button class="btn sm" onclick={() => api.openUrl(share.approval)}><Icon name="external" size={13} /> Open Tailscale</button>
              <button class="btn sm ghost" onclick={() => setShare(share.mode)}>Try again</button></div>
          </div>
        {:else if share.mode !== "off" && share.url}
          <div class="row pw"><span class="mono dsn">{share.url}</span>
            <button class="btn sm ghost" onclick={() => copy(share.url, "Link")}>Copy</button>
            <button class="btn sm ghost" onclick={() => api.openUrl(share.url)}>Open</button></div>
        {/if}
        {#if share.note}<small class="warnish">{share.note}</small>{/if}
        <small class="faint">{share.mode === "public" ? "Public through Funnel: anyone with the link can open it (Funnel allows three public sites at once)." : share.mode === "tailnet" ? "Only devices signed in to your tailnet can open it. PHP sees who's visiting as HTTP_TAILSCALE_USER_LOGIN." : "Open this site from your phone or laptop over Tailscale, or give it a public link."}
          {#if share.mode !== "off"} Apps that store their own address (WordPress, Laravel's APP_URL) may send visitors back to .{app.settings.tld}.{/if}</small>
      {/if}
    </div>
    <div class="dbbox">
      <b>Database</b>
      {#if db}
        <div class="creds selectable">
          <span class="faint">Engine</span><span>{({ postgres: "PostgreSQL", mariadb: "MariaDB", mysql: "MySQL" })[db.engine]} · {db.host}:{db.port}</span>
          <span class="faint">Database</span><span class="mono">{db.name}</span>
          <span class="faint">User</span><span class="mono">{db.user}</span>
          <span class="faint">Password</span>
          <span class="row pw">{#if db.password}<span class="mono">{showPass ? db.password : "••••••••••••"}</span>
              <button class="btn sm ghost" onclick={() => (showPass = !showPass)}>{showPass ? "Hide" : "Show"}</button>
              <button class="btn sm ghost" onclick={() => copy(db.password, "Password")}>Copy</button>{:else}<span class="faint">not stored on this computer</span>{/if}</span>
          <span class="faint">PDO</span><span class="row pw"><span class="mono dsn">{db.dsn}</span><button class="btn sm ghost" onclick={() => copy(db.dsn, "Connection string")}>Copy</button></span>
        </div>
        <div class="row">
          {#if db.adminer_url}<button class="btn sm" onclick={() => api.openUrl(db.adminer_url)}><Icon name="external" size={13} /> Open in Adminer</button>{/if}
          <span class="spacer"></span>
          {#if !dropOpen}
            <button class="btn sm danger" onclick={() => { dropOpen = true; dropAsk = ""; }}><Icon name="trash" size={13} /> Delete database</button>
          {/if}
        </div>
        {#if dropOpen}
          <div class="dropask">
            <small>This permanently deletes <b>{db.name}</b> and everything in it. Type the name to confirm.</small>
            <div class="row"><input bind:value={dropAsk} placeholder={db.name} />
              <button class="btn sm danger" disabled={dropAsk.trim() !== db.name || app.busy.db} onclick={dropDb}>Delete</button>
              <button class="btn sm ghost" onclick={() => (dropOpen = false)}>Cancel</button></div>
          </div>
        {/if}
      {:else}
        <small class="faint">Give this site its own database and user instead of sharing one. The password is kept in Windows Credential Manager.</small>
        <div class="row">
          <select bind:value={dbEngine} class="dbsel">
            {#each [["postgres", "PostgreSQL"], ["mariadb", "MariaDB"], ["mysql", "MySQL"]] as [id, label]}
              {#if app.components.find((c) => c.kind === id)?.installed.length}<option value={id}>{label}</option>{/if}
            {/each}
          </select>
          <button class="btn sm primary" disabled={app.busy.db} onclick={createDb}>{app.busy.db ? "Creating…" : "Create database"}</button>
        </div>
      {/if}
    </div>
    {#if git[editing.site.name]?.remote_url}
      <div class="field"><span class="faint">Remote</span><span class="mono selectable">{git[editing.site.name].remote_url}</span></div>
    {/if}
    {#snippet footer()}
      <button class="btn danger" onclick={() => remove(editing.site)}><Icon name="trash" size={14} /> Move to Recycle Bin</button>
      <span class="spacer"></span>
      <button class="btn ghost" onclick={() => (editing = null)}>Cancel</button>
      <button class="btn primary" onclick={saveSettings}>Save</button>
    {/snippet}
  </Modal>
{/if}

{#if logView}
  <Modal title="{logView.site.name} logs" onclose={() => (logView = null)} width={860}>
    <div class="row">
      <div class="seg">
        {#each [["php", "PHP errors"], ["error", "Server errors"], ["access", "Requests"]] as [k, label]}
          <button class:active={logView.kind === k} onclick={() => { logView.kind = k; loadLog(); }}>{label}</button>
        {/each}
      </div>
      <span class="spacer"></span>
      <button class="btn sm" onclick={loadLog}><Icon name="refresh" size={13} /> Refresh</button>
    </div>
    <pre class="logpre selectable">{logView.text}</pre>
  </Modal>
{/if}

{#if pulled}
  <Modal title="Finish setting up {pulled.site.name}" onclose={() => (pulled = null)}>
    <p class="muted" style="margin:0">This project may need these commands after cloning or pulling:</p>
    <pre class="cmds selectable">{pulled.commands.join("\n")}</pre>
    {#snippet footer()}
      <button class="btn ghost" onclick={() => (pulled = null)}>Skip</button>
      <button class="btn primary" onclick={() => { api.openTerminal(pulled.site.name); pulled = null; }}><Icon name="terminal" size={14} /> Open terminal here</button>
    {/snippet}
  </Modal>
{/if}

<style>
  .search { max-width: 320px; margin-bottom: 12px; }
  .empty { padding: 28px; display: grid; gap: 6px; justify-items: start; }
  .empty h3, .empty p { margin: 0; }
  .list { display: grid; gap: 8px; }
  .site { display: grid; grid-template-columns: minmax(230px, 1.5fr) 140px 56px minmax(170px, 1.1fr) 256px; gap: 14px; align-items: center; padding: 14px 14px 14px 18px; }
  .main { display: grid; gap: 2px; min-width: 0; }
  .site.parked { opacity: .62; border-style: dashed; }
  .site.parked:hover { opacity: 1; }
  .park.on { color: var(--ok); }
  .title { flex-wrap: wrap; gap: 6px; }
  .title b { font-size: 15px; }
  .link { border: none; background: none; padding: 0; color: var(--accent-2); cursor: pointer; display: inline-flex; align-items: center; gap: 5px; justify-self: start; font-size: 13px; }
  .link:hover { text-decoration: underline; }
  .path { font-size: 11.5px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .col { display: grid; gap: 5px; align-content: center; min-width: 0; }
  .lbl { font-size: 11px; text-transform: uppercase; letter-spacing: .06em; }
  .php select { height: 30px; font-size: 13px; }
  .static { font-size: 13px; }
  .gitline { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; min-width: 0; }
  .branch { gap: 4px; font-size: 13px; }
  .commit { font-size: 12px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .actions { display: flex; align-items: center; justify-content: flex-end; gap: 2px; }
  .cmds { margin: 0; padding: 12px; border-radius: 8px; background: var(--bg); border: 1px solid var(--line); }
  .field { display: grid; gap: 4px; }
  .toggle-row { gap: 16px; font-size: 13px; }
  .pill.err { color: var(--err); border-color: color-mix(in srgb, var(--err) 40%, transparent); background: color-mix(in srgb, var(--err) 10%, transparent); cursor: pointer; }
  .pill.share { cursor: pointer; color: #8fb8ff; border-color: color-mix(in srgb, #5b8def 40%, transparent); background: color-mix(in srgb, #5b8def 10%, transparent); }
  .pill.share.public { color: var(--accent-2); border-color: color-mix(in srgb, var(--accent) 45%, transparent); background: color-mix(in srgb, var(--accent) 10%, transparent); }
  .warnish { color: var(--warn); }
  .dbbox .seg { justify-self: start; }
  .dbbox { display: grid; gap: 8px; padding: 12px; border-radius: 10px; border: 1px solid var(--line); background: var(--bg); }
  .creds { display: grid; grid-template-columns: 90px 1fr; gap: 6px 10px; font-size: 13px; align-items: center; }
  .pw { gap: 4px; min-width: 0; }
  .dsn { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; }
  .dbsel { width: 160px; height: 30px; }
  .dropask { display: grid; gap: 6px; }
  .seg { display: inline-flex; padding: 3px; gap: 3px; border-radius: 9px; background: var(--bg); border: 1px solid var(--line); }
  .seg button { border: none; background: none; color: var(--text-2); padding: 5px 12px; border-radius: 6px; cursor: pointer; font-size: 13px; }
  .seg button.active { background: var(--bg-3); color: var(--text); }
  .logpre { margin: 0; height: 52vh; overflow: auto; padding: 12px 14px; border-radius: 8px; background: var(--bg); border: 1px solid var(--line); white-space: pre-wrap; word-break: break-all; font-size: 12px; color: var(--text-2); }
</style>
