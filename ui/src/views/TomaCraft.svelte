<script>
  import { onMount, onDestroy, tick } from "svelte";
  import { app, act, toast } from "../lib/store.svelte.js";
  import { api, on } from "../lib/api.js";
  import { bytes, pct } from "../lib/format.js";
  import Icon from "../components/Icon.svelte";
  import Toggle from "../components/Toggle.svelte";
  import Modal from "../components/Modal.svelte";

  const LOADERS = [
    { id: "vanilla", label: "Vanilla", color: "#5d9b3c", blurb: "Mojang's official server. No plugins or mods." },
    { id: "paper", label: "Paper", color: "#3f7bd9", blurb: "Fast, and runs Bukkit/Spigot plugins." },
    { id: "purpur", label: "Purpur", color: "#9a5ae0", blurb: "Paper with many extra settings." },
    { id: "fabric", label: "Fabric", color: "#c9a66b", blurb: "Lightweight mod loader." },
    { id: "forge", label: "Forge", color: "#7d8a9c", blurb: "The classic mod loader behind most big modpacks." },
    { id: "neoforge", label: "NeoForge", color: "#e0783c", blurb: "Forge's modern successor, for newer modpacks." },
    { id: "bedrock", label: "Bedrock", color: "#2fa58f", blurb: "For phones, consoles, and Minecraft for Windows." },
  ];
  const loaderOf = (id) => LOADERS.find((l) => l.id === id) ?? { id, label: "Custom", color: "#6e7686", blurb: "" };
  const STATE = { running: "Running", starting: "Starting…", stopping: "Stopping…", busy: "Working…", stopped: "Stopped" };
  const EULA = "https://aka.ms/MinecraftEULA";
  const PRIVACY = "https://go.microsoft.com/fwlink/?LinkId=521839";

  let servers = $state([]);
  let loaded = $state(false);
  let selected = $state(null);
  let tab = $state("console");
  const srv = $derived(servers.find((s) => s.id === selected));
  const addonsLabel = $derived(srv?.addons === "plugins" ? "Plugins" : "Mods");

  async function load() {
    servers = await api.craftServers().catch(() => servers);
    loaded = true;
  }
  let timer, unlisten;
  onMount(async () => {
    load();
    timer = setInterval(() => document.visibilityState === "visible" && load(), 2000);
    unlisten = await on("craft", load);
  });
  onDestroy(() => {
    clearInterval(timer);
    clearInterval(consoleTimer);
    unlisten?.();
  });

  const gb = (mb) => `${(mb / 1024).toFixed(mb % 1024 ? 1 : 0)} GB`;
  function uptime(s) {
    const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60);
    return h ? `${h}h ${m}m` : `${m}m`;
  }
  async function copy(text, what) {
    try {
      await navigator.clipboard.writeText(text);
      toast(`${what} copied`, "ok", 2000);
    } catch {
      toast("Couldn't copy to the clipboard", "error");
    }
  }
  const localAddr = (s) => (s.loader === "bedrock" || s.port !== 25565 ? `localhost:${s.port}` : "localhost");

  function open(id) {
    selected = id;
    tab = "console";
  }

  // ------------------------------------------------------------ start / stop
  let eulaFor = $state(null);
  async function start(s) {
    if (s.eula_needed) {
      eulaFor = s;
      return;
    }
    try {
      await act(`craft-${s.id}`, () => api.craftStart(s.id));
    } catch (e) {
      if (String(e).startsWith("EULA")) eulaFor = s;
    }
    load();
  }
  async function stop(s) {
    await act(`craft-${s.id}`, () => api.craftStop(s.id)).catch(() => {});
    load();
  }
  async function acceptEula() {
    const s = eulaFor;
    eulaFor = null;
    await act(`eula-${s.id}`, () => api.craftAcceptEula(s.id));
    await start({ ...s, eula_needed: false });
  }

  // ------------------------------------------------------------ console
  let lines = $state([]);
  let after = 0;
  let consoleEl = $state();
  let cmd = $state("");
  let history = [];
  let hpos = -1;
  let follow = true;
  let consoleTimer;
  let consoleKey = "";

  async function pollConsole() {
    if (!selected || tab !== "console") return;
    const key = selected;
    const c = await api.craftConsole(key, after).catch(() => null);
    if (!c || key !== selected) return;
    if (c.lines.length) {
      lines.push(...c.lines.map(([, l]) => l));
      if (lines.length > 2000) lines.splice(0, lines.length - 2000);
      after = c.lines[c.lines.length - 1][0];
      await tick();
      if (follow && consoleEl) consoleEl.scrollTop = consoleEl.scrollHeight;
    }
  }
  $effect(() => {
    const key = `${selected}|${tab}`;
    if (key === consoleKey) return;
    consoleKey = key;
    clearInterval(consoleTimer);
    if (selected && tab === "console") {
      lines = [];
      after = 0;
      follow = true;
      pollConsole();
      consoleTimer = setInterval(pollConsole, 1000);
    }
  });
  function onConsoleScroll() {
    if (!consoleEl) return;
    follow = consoleEl.scrollHeight - consoleEl.scrollTop - consoleEl.clientHeight < 40;
  }
  async function sendCmd() {
    const c = cmd.trim();
    if (!c) return;
    try {
      await api.craftSend(selected, c);
      history.unshift(c);
      history = history.slice(0, 50);
      hpos = -1;
      cmd = "";
      follow = true;
      setTimeout(pollConsole, 150);
    } catch (e) {
      toast(String(e), "error");
    }
  }
  function cmdKey(e) {
    if (e.key === "Enter") sendCmd();
    else if (e.key === "ArrowUp" && history.length) {
      hpos = Math.min(hpos + 1, history.length - 1);
      cmd = history[hpos];
      e.preventDefault();
    } else if (e.key === "ArrowDown") {
      hpos = Math.max(hpos - 1, -1);
      cmd = hpos < 0 ? "" : history[hpos];
      e.preventDefault();
    }
  }
  function lineClass(l) {
    if (l.startsWith("[Tomahawk]")) return "tk";
    if (l.startsWith("> ")) return "cmd";
    if (/\/(ERROR|FATAL)\]|\bERROR\]|Exception|^\s+at /.test(l)) return "err";
    if (/\/WARN\]|\bWARN\]/.test(l)) return "warn";
    if (/ joined the game| left the game|Player (dis)?connected/.test(l)) return "join";
    return "";
  }

  // ------------------------------------------------------------ tabs data
  let players = $state(null);
  let addName = $state({ allow: "", op: "", ban: "", reason: "" });
  let addons = $state([]);
  let search = $state({ q: "", hits: [], total: 0, loading: false, error: "" });
  let backups = $state([]);
  let restoreAsk = $state(null);
  let bots = $state([]);
  let bridge = $state(null);
  let draft = $state(null);
  let props = $state([]);
  let propsSaved = "";
  let versions = $state({ list: [], loading: false, pick: "" });
  let jars = $state([]);
  let removeAsk = $state(null); // "unregister" | "delete"
  let removeConfirm = $state("");

  async function loadTab() {
    const id = selected;
    const s = srv;
    if (!id || !s) return;
    if (tab === "players") players = await api.craftPlayers(id).catch((e) => (toast(String(e), "error"), null));
    if (tab === "addons") {
      addons = await api.craftAddons(id).catch(() => []);
      if (!search.hits.length) runSearch();
    }
    if (tab === "backups") backups = await api.craftBackups(id).catch(() => []);
    if (tab === "discord") {
      bots = (await api.bots().catch(() => [])).filter((b) => b.kind === "tomacord");
      bridge = structuredClone($state.snapshot(s.bridge)) ?? { bot: bots[0]?.id ?? "", channel_id: "", chat: true, events: true };
    }
    if (tab === "settings") {
      draft = {
        name: s.name, memory_mb: s.memory_mb, java: s.java, jvm_args: s.jvm_args, jar: s.jar,
        auto_start: s.auto_start, restart_on_crash: s.restart_on_crash, port: s.port,
      };
      props = (await api.craftProperties(id).catch(() => [])).map(([k, v]) => ({ k, v }));
      propsSaved = JSON.stringify(props);
      jars = s.loader === "bedrock" ? [] : await api.craftJars(id).catch(() => []);
      versions = { list: [], loading: false, pick: "" };
    }
  }
  let tabKey = "";
  $effect(() => {
    const key = `${selected}|${tab}`;
    if (key !== tabKey && srv) {
      tabKey = key;
      search = { q: "", hits: [], total: 0, loading: false, error: "" };
      loadTab();
    }
  });

  function fullUpdate(s, patch) {
    return {
      name: s.name, memory_mb: s.memory_mb, java: s.java, jvm_args: s.jvm_args, jar: s.jar, auto_start: s.auto_start,
      restart_on_crash: s.restart_on_crash, port: s.port, backups: s.backups, ...patch,
    };
  }

  // players
  async function playerAct(action, name, reason) {
    if (!name?.trim()) return;
    const msg = await act(`p-${action}-${name}`, () => api.craftPlayer(selected, action, name.trim(), reason)).catch(() => null);
    if (msg) toast(msg, "ok", 2500);
    setTimeout(loadTab, 700);
  }

  // addons
  let searchTimer;
  function onSearchInput() {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(runSearch, 400);
  }
  async function runSearch() {
    search.loading = true;
    search.error = "";
    try {
      const page = await api.craftAddonSearch(selected, search.q, 0);
      search.hits = page.hits;
      search.total = page.total;
    } catch (e) {
      search.error = String(e);
    }
    search.loading = false;
  }
  async function installAddon(h) {
    await act(`addon-${h.project_id}`, () => api.craftAddonInstall(selected, h.project_id), `Installing ${h.title}…`).catch(() => {});
    h.installed = true;
    setTimeout(loadTab, 2500);
  }

  // backups
  async function saveBackupPolicy(patch) {
    const s = srv;
    await act("backup-policy", () => api.craftUpdate(s.id, fullUpdate(s, { backups: { ...s.backups, ...patch } })));
    load();
  }

  // discord
  async function saveBridge(off) {
    await act("bridge", () => api.craftSetBridge(selected, off ? null : bridge), off ? "Discord relay turned off" : "Discord relay saved");
    load();
  }

  // settings
  const propsDirty = $derived(JSON.stringify(props) !== propsSaved);
  const propVal = (k) => props.find((p) => p.k === k)?.v ?? "";
  function setProp(k, v) {
    const p = props.find((x) => x.k === k);
    if (p) p.v = String(v);
    else props.push({ k, v: String(v) });
  }
  async function saveProps() {
    const before = Object.fromEntries(JSON.parse(propsSaved).map((p) => [p.k, p.v]));
    const changes = props.filter((p) => before[p.k] !== p.v).map((p) => [p.k, p.v]);
    await act("props", () => api.craftSetProperties(selected, changes), srv.pid ? "Saved. Restart the server to apply." : "Game settings saved");
    propsSaved = JSON.stringify(props);
  }
  async function saveGeneral() {
    await act("general", () => api.craftUpdate(selected, fullUpdate(srv, { ...draft, java: draft.java ? Number(draft.java) : null, port: Number(draft.port) })), "Settings saved");
    load();
  }
  async function loadVersions() {
    versions.loading = true;
    versions.list = await api.craftVersions(srv.loader).catch((e) => (toast(String(e), "error"), []));
    versions.pick = versions.list[0] ?? "";
    versions.loading = false;
  }
  async function changeVersion() {
    await act("version", () => api.craftChangeVersion(selected, versions.pick), `Installing ${versions.pick}…`);
    load();
  }
  async function removeServer() {
    const del = removeAsk === "delete";
    const name = srv.name;
    await act("remove", () => api.craftRemove(selected, del), del ? `${name} moved to the Recycle Bin` : `${name} removed from Tomahawk`);
    removeAsk = null;
    selected = null;
    load();
  }
  const memMax = $derived(Math.max(4096, Math.min(65536, Math.floor(((app.overview?.system.memory_total ?? 16 * 1024 ** 3) / 1024 ** 2) * 0.85 / 512) * 512)));

  // ------------------------------------------------------------ create / import
  let nw = $state(null);
  function openNew() {
    nw = {
      mode: "new", loader: "paper", name: "", versions: [], version: "", vloading: false, verror: "", memory: 2048,
      world: "new", worldPath: "", seed: "", gamemode: "survival", difficulty: "normal", eula: false,
      kind: "folder", path: "", copy: false, importName: "",
      packQuery: "", packHits: [], packLoading: false, pack: null, packFile: "",
    };
    loadNewVersions();
  }
  async function loadNewVersions() {
    if (!nw) return;
    const l = nw.loader;
    nw.vloading = true;
    nw.verror = "";
    try {
      const list = await api.craftVersions(l);
      if (nw?.loader !== l) return;
      nw.versions = list;
      nw.version = list[0] ?? "";
    } catch (e) {
      nw.verror = String(e);
      nw.versions = [];
    }
    nw.vloading = false;
  }
  function pickLoader(id) {
    nw.loader = id;
    nw.memory = id === "forge" || id === "neoforge" ? 4096 : 2048;
    nw.world = nw.world === "import" ? "new" : nw.world;
    loadNewVersions();
  }
  async function pickWorld(zip) {
    const p = zip ? await api.pickFile("World", ["zip", "mcworld"]) : await api.pickFolder();
    if (p) nw.worldPath = p;
  }
  async function create() {
    const req = {
      name: nw.name.trim(), loader: nw.loader, mc_version: nw.version, memory_mb: nw.loader === "bedrock" ? null : nw.memory, eula: nw.eula,
      world: nw.world === "import" && nw.worldPath ? nw.worldPath : null,
      seed: nw.world === "new" ? nw.seed : null, gamemode: nw.gamemode, difficulty: nw.difficulty, motd: null,
    };
    const id = await act("create", () => api.craftCreate(req), `Creating ${req.name}…`).catch(() => null);
    if (id) {
      nw = null;
      await load();
      open(id);
    }
  }
  async function searchPacks() {
    nw.packLoading = true;
    try {
      nw.packHits = (await api.craftModpacks(nw.packQuery, 0)).hits;
    } catch (e) {
      toast(String(e), "error");
    }
    nw.packLoading = false;
  }
  async function doImport() {
    const n = nw;
    let fn;
    if (n.kind === "folder") fn = () => api.craftImportFolder(n.path, n.importName, n.copy);
    else if (n.kind === "modrinth") fn = n.packFile ? () => api.craftImportMrpack(n.packFile, n.importName, n.eula) : () => api.craftImportModrinth(n.pack.project_id, n.eula);
    else fn = () => api.craftImportPack(n.path, n.importName, n.eula);
    const id = await act("import", fn, "Importing…").catch(() => null);
    if (id) {
      nw = null;
      await load();
      open(id);
    }
  }
  const canImport = $derived(
    nw && (nw.kind === "folder" ? !!nw.path : nw.kind === "modrinth" ? (nw.pack || nw.packFile) && nw.eula : nw.path && nw.eula),
  );
</script>

<div class="page">
  {#if !srv}
    <div class="page-head">
      <div>
        <h1>TomaCraft</h1>
        <p>Create, import and run Minecraft servers: Java (Vanilla, Paper, Purpur, Fabric, Forge, NeoForge) and Bedrock.</p>
      </div>
      <div class="spacer"></div>
      <button class="btn primary" onclick={openNew}><Icon name="plus" size={15} /> New server</button>
    </div>

    {#if loaded && !servers.length}
      <div class="card empty">
        <Icon name="cube" size={32} />
        <h3>No servers yet</h3>
        <p class="muted">Create one in a couple of clicks, or bring in a server folder, a Modrinth modpack or a CurseForge server pack. Java is downloaded for you.</p>
        <button class="btn primary" onclick={openNew}><Icon name="plus" size={15} /> New server</button>
      </div>
    {/if}

    <div class="servers">
      {#each servers as s (s.id)}
        {@const L = loaderOf(s.loader)}
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
        <div class="card scard" onclick={() => open(s.id)}>
          <div class="row">
            <div class="block" style="--c:{L.color}">{L.label.slice(0, 1)}</div>
            <div class="sname">
              <b>{s.name}</b>
              <span class="faint">{s.loader_label} {s.mc_version} · port {s.port}</span>
            </div>
            <span class="spacer"></span>
            <span class="state {s.state}"><span class="dot" class:on={s.state === "running"} class:off-enabled={s.state === "starting" || s.state === "stopping"}></span>{STATE[s.state]}</span>
          </div>
          {#if s.job}
            <div class="job"><span class="spin"><Icon name="refresh" size={13} /></span>{s.job}</div>
          {:else if s.last_error}
            <p class="errline">{s.last_error}</p>
          {:else if s.state === "running"}
            <p class="who">{s.players.length ? `${s.players.length}${s.max_players ? `/${s.max_players}` : ""} online: ${s.players.join(", ")}` : "Nobody online"}</p>
          {:else if s.eula_needed}
            <p class="who warnline">Needs the Minecraft EULA accepted before it starts</p>
          {/if}
          <div class="row foot">
            <span class="faint small">{s.pid && s.cpu != null ? `${pct(s.cpu)} CPU · ${bytes(s.memory_used)} · up ${uptime(s.uptime_secs)}` : s.auto_start ? "Starts with Start all" : ""}</span>
            <span class="spacer"></span>
            {#if s.state === "busy"}
              <button class="btn sm" disabled>Working…</button>
            {:else}
              <button class="btn sm" disabled={app.busy[`craft-${s.id}`] || s.state === "stopping"}
                onclick={(e) => { e.stopPropagation(); s.pid ? stop(s) : start(s); }}>
                <Icon name={s.pid ? "stop" : "play"} size={13} /> {s.pid ? "Stop" : "Start"}
              </button>
            {/if}
          </div>
        </div>
      {/each}
    </div>
  {:else}
    {@const s = srv}
    {@const L = loaderOf(s.loader)}
    <div class="page-head detail-head">
      <button class="btn ghost back" onclick={() => (selected = null)}>← Servers</button>
      <div class="block big" style="--c:{L.color}">{L.label.slice(0, 1)}</div>
      <div class="titles">
        <h1>{s.name}</h1>
        <p class="row">
          <span class="state {s.state}"><span class="dot" class:on={s.state === "running"} class:off-enabled={s.state === "starting" || s.state === "stopping"}></span>{STATE[s.state]}</span>
          <span class="faint">· {s.loader_label} {s.mc_version}{s.loader_version ? ` (${s.loader_version})` : ""}</span>
          {#if s.state === "running"}<span class="faint">· {s.players.length}{s.max_players ? `/${s.max_players}` : ""} online</span>{/if}
          {#if s.pid && s.cpu != null}<span class="faint">· {pct(s.cpu)} CPU · {bytes(s.memory_used)}</span>{/if}
        </p>
      </div>
      <div class="spacer"></div>
      <button class="icon-btn" title="Open server folder" onclick={() => api.openPath(s.path)}><Icon name="folder" size={17} /></button>
      {#if s.state === "stopping"}
        <button class="btn danger" onclick={() => act(`craft-${s.id}`, () => api.craftKill(s.id), "Server ended").then(load)}>End now</button>
      {/if}
      {#if s.state === "running" || s.state === "starting"}
        <button class="btn" disabled={app.busy[`craft-${s.id}`]} onclick={() => act(`craft-${s.id}`, () => api.craftRestart(s.id), "Restarting…").then(load)}><Icon name="restart" size={14} /> Restart</button>
      {/if}
      <button class="btn" class:primary={!s.pid} disabled={app.busy[`craft-${s.id}`] || s.state === "busy" || s.state === "stopping"}
        onclick={() => (s.pid ? stop(s) : start(s))}>
        <Icon name={s.pid ? "stop" : "play"} size={14} /> {s.pid ? "Stop" : "Start"}
      </button>
    </div>

    <div class="addr">
      <span class="faint">Join at</span>
      <button class="chip mono" title="Copy" onclick={() => copy(localAddr(s), "Address")}>{localAddr(s)} <Icon name="copy" size={12} /></button>
      <span class="faint small">on this PC</span>
      {#if s.lan_address}
        <button class="chip mono" title="Copy" onclick={() => copy(s.lan_address, "Address")}>{s.lan_address} <Icon name="copy" size={12} /></button>
        <span class="faint small">on your network</span>
      {/if}
      {#if s.loader === "bedrock"}<span class="faint small">· Bedrock uses UDP</span>{/if}
    </div>

    {#if s.eula_needed}
      <div class="notice"><Icon name="alert" size={16} /><span>Minecraft's EULA has to be accepted before this server can start.</span>
        <button class="btn sm ghost" onclick={() => api.openUrl(EULA)}>Read it</button>
        <button class="btn sm" onclick={() => (eulaFor = s)}>Accept…</button></div>
    {/if}
    {#if s.job}
      <div class="notice info"><span class="spin"><Icon name="refresh" size={15} /></span><span>{s.job}</span></div>
    {:else if s.last_error}
      <div class="notice err"><Icon name="alert" size={16} /><span>{s.last_error}</span>
        <button class="icon-btn" title="Dismiss" onclick={() => api.craftClearError(s.id).then(load)}><Icon name="x" size={14} /></button></div>
    {/if}

    <div class="tabs">
      {#each [["console", "Console", "terminal"], ["players", "Players", "users"], ...(s.addons ? [["addons", addonsLabel, "puzzle"]] : []), ["backups", "Backups", "archive"], ["discord", "Discord", "bot"], ["settings", "Settings", "settings"]] as [t, label, icon]}
        <button class:active={tab === t} onclick={() => (tab = t)}><Icon name={icon} size={15} /> {label}</button>
      {/each}
    </div>

    {#if tab === "console"}
      <div class="card console-card">
        <pre class="console" bind:this={consoleEl} onscroll={onConsoleScroll}>{#each lines as l}<span class={lineClass(l)}>{l}
</span>{/each}{#if !lines.length}<span class="faint">Nothing yet. Start the server to see its console.</span>{/if}</pre>
        <div class="cmdline">
          <span class="faint mono">&gt;</span>
          <input class="mono" bind:value={cmd} onkeydown={cmdKey} disabled={!s.pid} placeholder={s.pid ? (s.loader === "bedrock" ? "Command, e.g. list or say Hello" : "Command, e.g. list, say Hello, op Steve") : "Start the server to send commands"} />
          <button class="btn sm" disabled={!s.pid || !cmd.trim()} onclick={sendCmd}><Icon name="send" size={13} /> Send</button>
        </div>
      </div>

    {:else if tab === "players"}
      {#if players}
        <div class="pgrid">
          <div class="card panel">
            <h3>Online now <span class="faint">{players.online.length}</span></h3>
            {#if !players.running}<p class="faint">The server is stopped.</p>
            {:else if !players.online.length}<p class="faint">Nobody's on right now.</p>{/if}
            {#each players.online as p}
              <div class="prow"><span class="face">{p.slice(0, 1).toUpperCase()}</span><b>{p}</b>
                {#if players.ops.includes(p)}<span class="pill accent">op</span>{/if}
                <span class="spacer"></span>
                {#if !players.ops.includes(p)}<button class="btn sm ghost" onclick={() => playerAct("op", p)}>Make op</button>{/if}
                <button class="btn sm ghost" onclick={() => playerAct("kick", p)}>Kick</button>
                {#if players.can_ban}<button class="btn sm ghost danger" onclick={() => playerAct("ban", p)}>Ban</button>{/if}
              </div>
            {/each}
          </div>

          <div class="card panel">
            <div class="row"><h3>Allow list</h3><span class="spacer"></span>
              <span class="faint small">{players.allow_list_on ? "Only these players can join" : "Off: anyone can join"}</span>
              <Toggle checked={players.allow_list_on} label="Allow list" onchange={(v) => playerAct(v ? "allow_list_on" : "allow_list_off", "x")} /></div>
            <form class="addrow" onsubmit={(e) => { e.preventDefault(); playerAct("allow", addName.allow); addName.allow = ""; }}>
              <input bind:value={addName.allow} placeholder={players.bedrock ? "Gamertag" : "Player name"} /><button class="btn sm" disabled={!addName.allow.trim()}>Add</button></form>
            {#each players.allow_list as p}
              <div class="prow"><span class="face">{p.slice(0, 1).toUpperCase()}</span><span>{p}</span><span class="spacer"></span>
                <button class="icon-btn" title="Remove" onclick={() => playerAct("disallow", p)}><Icon name="x" size={14} /></button></div>
            {:else}<p class="faint small">Nobody listed.</p>{/each}
          </div>

          <div class="card panel">
            <h3>Operators</h3>
            <form class="addrow" onsubmit={(e) => { e.preventDefault(); playerAct("op", addName.op); addName.op = ""; }}>
              <input bind:value={addName.op} placeholder={players.bedrock ? "Gamertag" : "Player name"} /><button class="btn sm" disabled={!addName.op.trim()}>Add</button></form>
            {#each players.ops as p}
              <div class="prow"><span class="face op">{p.slice(0, 1).toUpperCase()}</span><span>{p}</span><span class="spacer"></span>
                <button class="icon-btn" title="Remove operator" onclick={() => playerAct("deop", p)}><Icon name="x" size={14} /></button></div>
            {:else}<p class="faint small">No operators.</p>{/each}
            {#if players.bedrock}<p class="faint small">Bedrock players have to join once before they can be made operators while the server is stopped.</p>{/if}
          </div>

          {#if players.can_ban}
            <div class="card panel">
              <h3>Banned</h3>
              <form class="addrow" onsubmit={(e) => { e.preventDefault(); playerAct("ban", addName.ban, addName.reason); addName.ban = ""; addName.reason = ""; }}>
                <input bind:value={addName.ban} placeholder="Player name" /><input bind:value={addName.reason} placeholder="Reason (optional)" />
                <button class="btn sm" disabled={!addName.ban.trim()}>Ban</button></form>
              {#each players.banned as b}
                <div class="prow"><span class="face ban">{b.name.slice(0, 1).toUpperCase()}</span><span>{b.name}</span><span class="faint small reason">{b.reason}</span><span class="spacer"></span>
                  <button class="btn sm ghost" onclick={() => playerAct("unban", b.name)}>Unban</button></div>
              {:else}<p class="faint small">Nobody's banned.</p>{/each}
            </div>
          {/if}
        </div>
        {#if !players.running && !players.bedrock}<p class="faint small note">While the server is stopped, changes are written to its files (looked up with Mojang for online-mode servers).</p>{/if}
      {/if}

    {:else if tab === "addons"}
      <div class="agrid">
        <div class="card panel">
          <div class="row"><h3>Installed {addonsLabel.toLowerCase()} <span class="faint">{addons.length}</span></h3><span class="spacer"></span>
            <button class="icon-btn" title="Open folder" onclick={() => api.openPath(`${s.path}\\${s.addons}`)}><Icon name="folder" size={15} /></button></div>
          {#if s.pid}<p class="faint small">Stop the server to turn off or remove {addonsLabel.toLowerCase()} (Windows keeps loaded files locked). New ones load on the next restart.</p>{/if}
          {#each addons as a (a.file)}
            <div class="arow" class:off={!a.enabled}>
              <div class="aname"><b>{a.title}</b><span class="faint small mono">{a.version || a.file}</span></div>
              <span class="spacer"></span>
              <Toggle checked={a.enabled} disabled={!!s.pid} label="Enabled"
                onchange={(v) => act(`t-${a.file}`, () => api.craftAddonToggle(s.id, a.file, v)).then(loadTab).catch(() => {})} />
              <button class="icon-btn" title={s.pid ? "Stop the server first" : "Move to the Recycle Bin"} disabled={!!s.pid}
                onclick={() => act(`rm-${a.file}`, () => api.craftAddonRemove(s.id, a.file), `${a.title} removed`).then(loadTab).catch(() => {})}><Icon name="trash" size={15} /></button>
            </div>
          {:else}<p class="faint">None yet. Find some on the right.</p>{/each}
        </div>
        <div class="card panel">
          <div class="row"><h3>Get from Modrinth</h3><span class="spacer"></span><span class="faint small">for {s.loader_label} {s.mc_version}</span></div>
          <input bind:value={search.q} oninput={onSearchInput} placeholder="Search {addonsLabel.toLowerCase()}…" />
          {#if search.loading}<div class="row faint"><span class="spin"><Icon name="refresh" size={14} /></span> Searching…</div>{/if}
          {#if search.error}<p class="err-text">{search.error}</p>{/if}
          <div class="hits">
            {#each search.hits as h (h.project_id)}
              <div class="hit">
                {#if h.icon_url}<img src={h.icon_url} alt="" />{:else}<div class="hicon"><Icon name="puzzle" size={18} /></div>{/if}
                <div class="htext"><div class="row"><b>{h.title}</b><span class="faint small">by {h.author}</span></div>
                  <span class="faint small">{h.description}</span>
                  <span class="faint tiny">{h.downloads >= 1e6 ? `${(h.downloads / 1e6).toFixed(1)}M` : h.downloads >= 1e3 ? `${Math.round(h.downloads / 1e3)}k` : h.downloads} downloads</span></div>
                {#if h.installed}<span class="pill ok">Installed</span>
                {:else}<button class="btn sm" disabled={!!s.job || app.busy[`addon-${h.project_id}`]} onclick={() => installAddon(h)}><Icon name="download" size={13} /> Install</button>{/if}
              </div>
            {:else}{#if !search.loading && !search.error}<p class="faint small">Nothing found for this version.</p>{/if}{/each}
          </div>
          <p class="faint tiny">Required dependencies are installed too. Downloads come from Modrinth and are checked against their checksums.</p>
        </div>
      </div>

    {:else if tab === "backups"}
      <div class="bgrid">
        <div class="card panel">
          <div class="row"><h3>Automatic backups</h3><span class="spacer"></span>
            <Toggle checked={s.backups.enabled} label="Automatic backups" onchange={(v) => saveBackupPolicy({ enabled: v })} /></div>
          <div class="grid2" class:dim={!s.backups.enabled}>
            <label class="field">Every
              <select value={s.backups.every_hours} onchange={(e) => saveBackupPolicy({ every_hours: Number(e.currentTarget.value) })}>
                {#each [1, 2, 3, 6, 12, 24, 48, 168] as h}<option value={h}>{h === 168 ? "week" : h === 1 ? "hour" : `${h} hours`}</option>{/each}
              </select></label>
            <label class="field">Keep
              <select value={s.backups.keep} onchange={(e) => saveBackupPolicy({ keep: Number(e.currentTarget.value) })}>
                {#each [3, 5, 10, 20, 50] as k}<option value={k}>last {k}</option>{/each}
              </select></label>
          </div>
          <label class="row check"><input type="checkbox" checked={s.backups.only_if_played} onchange={(e) => saveBackupPolicy({ only_if_played: e.currentTarget.checked })} />
            Skip when nobody has played since the last backup</label>
          <p class="faint small">Backups are safe while the server runs: saving pauses for a moment, then picks up again. Manual and pre-restore backups are never deleted automatically.</p>
        </div>
        <div class="card panel">
          <div class="row"><h3>Backups <span class="faint">{backups.length}</span></h3><span class="spacer"></span>
            <button class="btn sm ghost" onclick={() => api.openPath(s.backups_path)}><Icon name="folder" size={13} /> Open folder</button>
            <button class="btn sm primary" disabled={!!s.job} onclick={() => act("backup", () => api.craftBackup(s.id), "Backing up…").then(() => setTimeout(loadTab, 1500)).catch(() => {})}><Icon name="archive" size={13} /> Back up now</button></div>
          {#each backups as b (b.name)}
            <div class="brow">
              <div class="aname"><b>{new Date(b.created * 1000).toLocaleString([], { dateStyle: "medium", timeStyle: "short" })}</b>
                <span class="faint small">{b.auto ? "automatic" : b.name.includes("before-restore") ? "before a restore" : "manual"} · {bytes(b.size)}</span></div>
              <span class="spacer"></span>
              <button class="btn sm ghost" disabled={!!s.pid || !!s.job} title={s.pid ? "Stop the server first" : ""} onclick={() => (restoreAsk = b)}>Restore</button>
              <button class="icon-btn" title="Move to the Recycle Bin" onclick={() => act(`bd-${b.name}`, () => api.craftBackupDelete(s.id, b.name)).then(loadTab).catch(() => {})}><Icon name="trash" size={15} /></button>
            </div>
          {:else}<p class="faint">No backups yet.</p>{/each}
        </div>
      </div>

    {:else if tab === "discord"}
      <div class="card panel narrow">
        <h3>Relay to Discord</h3>
        <p class="muted">A TomaCord bot posts {s.loader === "bedrock" ? "joins and leaves" : "chat, joins, deaths and advancements"} to a channel, and messages in that channel appear in the game. The bot also gets a <span class="mono">/minecraft</span> command that shows who's online.</p>
        {#if !bots.length}
          <div class="notice"><Icon name="alert" size={16} /><span>You need a TomaCord bot first.</span>
            <button class="btn sm" onclick={() => (app.view = "tomacord")}>Open TomaCord</button></div>
        {:else if bridge}
          <div class="grid2">
            <label class="field">Bot
              <select bind:value={bridge.bot}>{#each bots as b}<option value={b.id}>{b.name}</option>{/each}</select></label>
            <label class="field">Channel ID
              <input class="mono" bind:value={bridge.channel_id} placeholder="123456789012345678" />
              <small>Right-click the channel → Copy Channel ID (turn on Developer Mode in Discord's Advanced settings).</small></label>
          </div>
          <label class="row check"><input type="checkbox" bind:checked={bridge.chat} /> Chat both ways</label>
          <label class="row check"><input type="checkbox" bind:checked={bridge.events} /> Joins, leaves, deaths, advancements, server start/stop</label>
          {#if bridge.chat}<p class="faint small">Reading Discord messages needs the bot's <b>Message Content</b> intent (Developer Portal → Bot → Privileged Gateway Intents).{s.loader === "bedrock" ? " Bedrock servers don't report in-game chat, so only Discord → game works." : ""}</p>{/if}
          <div class="row">
            {#if s.bridge}<button class="btn ghost" onclick={() => saveBridge(true)}>Turn off</button>{/if}
            <span class="spacer"></span>
            <button class="btn primary" disabled={!bridge.bot || !bridge.channel_id || app.busy.bridge} onclick={() => saveBridge(false)}>Save</button>
          </div>
          <p class="faint small">Saving restarts the bot if it's running, so it picks up the change.</p>
        {/if}
      </div>

    {:else if tab === "settings" && draft}
      <div class="sgrid">
        <div class="card panel">
          <h3>Server</h3>
          <div class="grid2">
            <label class="field">Name<input bind:value={draft.name} /></label>
            <label class="field">Port<input type="number" min="1" max="65535" bind:value={draft.port} /></label>
          </div>
          {#if s.loader !== "bedrock"}
            <label class="field">Memory <b class="memval">{gb(draft.memory_mb)}</b>
              <input type="range" min="1024" max={memMax} step="512" bind:value={draft.memory_mb} />
              <small>{s.addons === "mods" ? "Modpacks usually want 6–8 GB. " : ""}This PC has {bytes(app.overview?.system.memory_total)}.</small></label>
            <div class="grid2">
              <label class="field">Java
                <select bind:value={draft.java}>
                  <option value={null}>Automatic (Java {s.java_auto})</option>
                  {#each [8, 11, 17, 21, 25] as j}<option value={j}>Java {j}</option>{/each}
                </select></label>
              <label class="field">Server jar
                <select bind:value={draft.jar}>
                  <option value={null}>{s.loader === "custom" ? "Pick one…" : "Automatic"}</option>
                  {#each jars as j}<option value={j}>{j}</option>{/each}
                </select></label>
            </div>
            <label class="field">Extra Java arguments<input class="mono" bind:value={draft.jvm_args} placeholder="e.g. -XX:+UseZGC" /></label>
          {/if}
          <label class="row check"><Toggle checked={draft.auto_start} label="Start with Start all" onchange={(v) => (draft.auto_start = v)} /> Start with Tomahawk's Start all</label>
          <label class="row check"><Toggle checked={draft.restart_on_crash} label="Restart after a crash" onchange={(v) => (draft.restart_on_crash = v)} /> Restart if it crashes (up to 3 times in 10 minutes)</label>
          <div class="row"><span class="faint small">{s.pid ? "Changes apply on the next start." : ""}</span><span class="spacer"></span>
            <button class="btn primary" disabled={app.busy.general} onclick={saveGeneral}>Save</button></div>
        </div>

        <div class="card panel">
          <div class="row"><h3>Game</h3><span class="spacer"></span>{#if propsDirty}<button class="btn sm primary" disabled={app.busy.props} onclick={saveProps}>Save game settings</button>{/if}</div>
          {#if !props.length}<p class="faint">The server writes its settings file the first time it starts.</p>{/if}
          <div class="grid2">
            <label class="field">{s.loader === "bedrock" ? "Server name" : "Message of the day"}
              <input value={propVal(s.loader === "bedrock" ? "server-name" : "motd")} oninput={(e) => setProp(s.loader === "bedrock" ? "server-name" : "motd", e.currentTarget.value)} /></label>
            <label class="field">Max players<input type="number" min="1" value={propVal("max-players")} oninput={(e) => setProp("max-players", e.currentTarget.value)} /></label>
            <label class="field">Game mode
              <select value={propVal("gamemode")} onchange={(e) => setProp("gamemode", e.currentTarget.value)}>
                {#each ["survival", "creative", "adventure"] as g}<option value={g}>{g[0].toUpperCase() + g.slice(1)}</option>{/each}</select></label>
            <label class="field">Difficulty
              <select value={propVal("difficulty")} onchange={(e) => setProp("difficulty", e.currentTarget.value)}>
                {#each ["peaceful", "easy", "normal", "hard"] as g}<option value={g}>{g[0].toUpperCase() + g.slice(1)}</option>{/each}</select></label>
            <label class="field">View distance<input type="number" min="3" max="32" value={propVal("view-distance")} oninput={(e) => setProp("view-distance", e.currentTarget.value)} /></label>
            <label class="field">World seed<input value={propVal("level-seed")} oninput={(e) => setProp("level-seed", e.currentTarget.value)} placeholder="random" /><small>Only used when a new world is made.</small></label>
          </div>
          <div class="toggles">
            {#each (s.loader === "bedrock" ? [["allow-cheats", "Cheats"], ["online-mode", "Xbox sign-in required"]] : [["pvp", "PvP"], ["online-mode", "Mojang sign-in required (online mode)"], ["allow-flight", "Allow flight"], ["hardcore", "Hardcore"], ["enable-command-block", "Command blocks"]]) as [k, label]}
              <label class="row check"><Toggle checked={propVal(k) === "true"} {label} onchange={(v) => setProp(k, v)} /> {label}</label>
            {/each}
          </div>
          <details>
            <summary>All settings ({props.length})</summary>
            <div class="allprops">
              {#each props as p}
                <span class="mono faint">{p.k}</span><input class="mono" bind:value={p.v} />
              {/each}
            </div>
          </details>
        </div>

        <div class="card panel">
          <h3>Version</h3>
          <p class="muted">{s.loader_label} {s.mc_version || "(unknown)"}{s.loader_version ? ` · ${s.loader === "paper" || s.loader === "purpur" ? "build" : "loader"} ${s.loader_version}` : ""}</p>
          {#if s.loader === "custom"}
            <p class="faint small">To update a custom server, replace its jar in the server folder.</p>
          {:else if !versions.list.length}
            <button class="btn sm" disabled={versions.loading} onclick={loadVersions}>{versions.loading ? "Loading…" : s.loader === "bedrock" ? "Check for an update" : "Change version…"}</button>
          {:else}
            <div class="row"><select bind:value={versions.pick}>{#each versions.list as v}<option value={v}>{v}{v === s.mc_version ? " (current)" : ""}</option>{/each}</select>
              <button class="btn sm" disabled={!!s.pid || !!s.job || !versions.pick} onclick={changeVersion}>{s.loader === "bedrock" ? "Update" : "Install"}</button></div>
            <p class="faint small">{s.pid ? "Stop the server first. " : ""}Back up first: a world can't go back to an older version once it's been opened in a newer one.</p>
          {/if}
        </div>

        <div class="card panel">
          <h3>Folder</h3>
          <div class="row"><span class="mono path">{s.path}</span><button class="btn sm" onclick={() => api.openPath(s.path)}><Icon name="folder" size={13} /> Open</button></div>
          <div class="row danger-zone">
            <button class="btn sm danger" disabled={!!s.pid} onclick={() => { removeAsk = "unregister"; removeConfirm = ""; }}>Remove from Tomahawk</button>
            {#if !s.adopted}<button class="btn sm danger" disabled={!!s.pid} onclick={() => { removeAsk = "delete"; removeConfirm = ""; }}><Icon name="trash" size={13} /> Delete server and files</button>{/if}
          </div>
          {#if s.adopted}<p class="faint small">This folder was added in place, so Tomahawk never deletes it.</p>{/if}
        </div>
      </div>
    {/if}
  {/if}
</div>

{#if eulaFor}
  <Modal title="Minecraft EULA" onclose={() => (eulaFor = null)} width={460}>
    <p class="muted">To run a Minecraft server you have to agree to Mojang's End User License Agreement. Tomahawk records your agreement in the server's <span class="mono">eula.txt</span>.</p>
    <button class="btn ghost sm link" onclick={() => api.openUrl(EULA)}><Icon name="external" size={13} /> Read the Minecraft EULA</button>
    {#snippet footer()}
      <button class="btn ghost" onclick={() => (eulaFor = null)}>Cancel</button>
      <button class="btn primary" onclick={acceptEula}>I agree, start the server</button>
    {/snippet}
  </Modal>
{/if}

{#if restoreAsk}
  <Modal title="Restore this backup?" onclose={() => (restoreAsk = null)} width={460}>
    <p class="muted">The world goes back to {new Date(restoreAsk.created * 1000).toLocaleString([], { dateStyle: "medium", timeStyle: "short" })}. The current world is backed up first, so you can undo this.</p>
    {#snippet footer()}
      <button class="btn ghost" onclick={() => (restoreAsk = null)}>Cancel</button>
      <button class="btn primary" onclick={() => { const b = restoreAsk; restoreAsk = null; act("restore", () => api.craftRestore(selected, b.name), "Restoring…").then(load).catch(() => {}); }}>Restore</button>
    {/snippet}
  </Modal>
{/if}

{#if removeAsk && srv}
  <Modal title={removeAsk === "delete" ? `Delete ${srv.name}?` : `Remove ${srv.name}?`} onclose={() => (removeAsk = null)} width={460}>
    {#if removeAsk === "delete"}
      <p class="muted">The server folder, including its world, goes to the Recycle Bin. Backups in <span class="mono">minecraft-backups</span> are kept. Type the server's name to confirm.</p>
      <input bind:value={removeConfirm} placeholder={srv.name} />
    {:else}
      <p class="muted">Tomahawk forgets this server. Its folder stays where it is: <span class="mono">{srv.path}</span></p>
    {/if}
    {#snippet footer()}
      <button class="btn ghost" onclick={() => (removeAsk = null)}>Cancel</button>
      <button class="btn primary" disabled={removeAsk === "delete" && removeConfirm.trim() !== srv.name} onclick={removeServer}>{removeAsk === "delete" ? "Delete" : "Remove"}</button>
    {/snippet}
  </Modal>
{/if}

{#if nw}
  <Modal title={nw.mode === "new" ? "New Minecraft server" : "Import a server"} onclose={() => (nw = null)} width={660}>
    <div class="seg">
      <button class:active={nw.mode === "new"} onclick={() => (nw.mode = "new")}><Icon name="plus" size={13} /> New</button>
      <button class:active={nw.mode === "import"} onclick={() => (nw.mode = "import")}><Icon name="upload" size={13} /> Import</button>
    </div>

    {#if nw.mode === "new"}
      <div class="types">
        {#each LOADERS as l}
          <button class="type" class:active={nw.loader === l.id} onclick={() => pickLoader(l.id)}>
            <span class="block sm" style="--c:{l.color}">{l.label.slice(0, 1)}</span>
            <span class="tt"><b>{l.label}</b><span class="faint">{l.blurb}</span></span>
          </button>
        {/each}
      </div>
      <div class="grid2">
        <label class="field">Name<input bind:value={nw.name} placeholder="e.g. Survival" /></label>
        <label class="field">{nw.loader === "bedrock" ? "Version (latest release)" : "Minecraft version"}
          {#if nw.vloading}<select disabled><option>Loading…</option></select>
          {:else if nw.verror}<input disabled value="Couldn't load versions" /><small class="err-text">{nw.verror}</small>
          {:else}<select bind:value={nw.version} disabled={nw.loader === "bedrock"}>{#each nw.versions as v}<option value={v}>{v}</option>{/each}</select>{/if}</label>
      </div>
      {#if nw.loader !== "bedrock"}
        <label class="field">Memory <b class="memval">{gb(nw.memory)}</b>
          <input type="range" min="1024" max={memMax} step="512" bind:value={nw.memory} /></label>
      {/if}
      <div class="seg small-seg">
        <button class:active={nw.world === "new"} onclick={() => (nw.world = "new")}>New world</button>
        <button class:active={nw.world === "import"} onclick={() => (nw.world = "import")}>Use an existing world</button>
      </div>
      {#if nw.world === "new"}
        <div class="grid3">
          <label class="field">Seed<input bind:value={nw.seed} placeholder="random" /></label>
          <label class="field">Game mode<select bind:value={nw.gamemode}>{#each ["survival", "creative", "adventure"] as g}<option value={g}>{g[0].toUpperCase() + g.slice(1)}</option>{/each}</select></label>
          <label class="field">Difficulty<select bind:value={nw.difficulty}>{#each ["peaceful", "easy", "normal", "hard"] as g}<option value={g}>{g[0].toUpperCase() + g.slice(1)}</option>{/each}</select></label>
        </div>
      {:else}
        <div class="row pickrow">
          <span class="mono path">{nw.worldPath || (nw.loader === "bedrock" ? "A Bedrock world folder or .mcworld/.zip" : "A world folder (with level.dat) or .zip, e.g. from %APPDATA%\\.minecraft\\saves")}</span>
          <button class="btn sm" onclick={() => pickWorld(false)}>Folder…</button><button class="btn sm" onclick={() => pickWorld(true)}>.zip…</button>
        </div>
      {/if}
      <label class="row check eula"><input type="checkbox" bind:checked={nw.eula} />
        <span>I agree to the <a href="#top" onclick={(e) => { e.preventDefault(); api.openUrl(EULA); }}>Minecraft EULA</a>{#if nw.loader === "bedrock"} and the <a href="#top" onclick={(e) => { e.preventDefault(); api.openUrl(PRIVACY); }}>Microsoft Privacy Statement</a>{/if}.</span></label>
    {:else}
      <div class="types imports">
        {#each [["folder", "Server folder", "A server you already have. Use it where it is, or copy it into Tomahawk.", "folder"], ["modrinth", "Modrinth modpack", "Search Modrinth or open a .mrpack file. The server-side mods are downloaded.", "puzzle"], ["pack", "CurseForge server pack", "The server-files .zip a CurseForge modpack publishes.", "archive"]] as [k, label, blurb, icon]}
          <button class="type" class:active={nw.kind === k} onclick={() => { nw.kind = k; nw.path = ""; }}>
            <span class="ticon"><Icon name={icon} size={18} /></span><span class="tt"><b>{label}</b><span class="faint">{blurb}</span></span></button>
        {/each}
      </div>
      {#if nw.kind === "folder"}
        <div class="row pickrow"><span class="mono path">{nw.path || "No folder picked"}</span>
          <button class="btn sm" onclick={async () => { const p = await api.pickFolder(); if (p) nw.path = p; }}>Choose folder…</button></div>
        <div class="grid2">
          <label class="field">Name<input bind:value={nw.importName} placeholder="the folder's name" /></label>
          <label class="field">Files
            <select bind:value={nw.copy}><option value={false}>Use the folder where it is</option><option value={true}>Copy it into Tomahawk</option></select></label>
        </div>
        <p class="faint small">Tomahawk works out the type (Vanilla, Paper, Fabric, Forge, NeoForge, Bedrock or any server jar) and keeps the server's own settings and port.</p>
      {:else if nw.kind === "modrinth"}
        <form class="addrow" onsubmit={(e) => { e.preventDefault(); searchPacks(); }}>
          <input bind:value={nw.packQuery} placeholder="Search modpacks, e.g. Cobblemon, Fabulously Optimized…" />
          <button class="btn sm" disabled={nw.packLoading}>{nw.packLoading ? "Searching…" : "Search"}</button></form>
        <div class="hits packs">
          {#each nw.packHits as h (h.project_id)}
            <button class="hit pick" class:active={nw.pack?.project_id === h.project_id} onclick={() => { nw.pack = h; nw.packFile = ""; }}>
              {#if h.icon_url}<img src={h.icon_url} alt="" />{:else}<div class="hicon"><Icon name="puzzle" size={18} /></div>{/if}
              <div class="htext"><b>{h.title}</b><span class="faint small">{h.description}</span></div></button>
          {/each}
        </div>
        <div class="row pickrow"><span class="faint small">or</span><span class="mono path">{nw.packFile || "a .mrpack file"}</span>
          <button class="btn sm" onclick={async () => { const p = await api.pickFile("Modrinth modpack", ["mrpack"]); if (p) { nw.packFile = p; nw.pack = null; } }}>Choose file…</button></div>
      {:else}
        <div class="row pickrow"><span class="mono path">{nw.path || "No file picked"}</span>
          <button class="btn sm" onclick={async () => { const p = await api.pickFile("Server pack", ["zip"]); if (p) nw.path = p; }}>Choose .zip…</button></div>
        <label class="field">Name<input bind:value={nw.importName} placeholder="the file's name" /></label>
      {/if}
      {#if nw.kind !== "folder"}
        <label class="row check eula"><input type="checkbox" bind:checked={nw.eula} />
          <span>I agree to the <a href="#top" onclick={(e) => { e.preventDefault(); api.openUrl(EULA); }}>Minecraft EULA</a>.</span></label>
      {/if}
    {/if}

    {#snippet footer()}
      <button class="btn ghost" onclick={() => (nw = null)}>Cancel</button>
      {#if nw.mode === "new"}
        <button class="btn primary" disabled={!nw.name.trim() || !nw.eula || (!nw.version && nw.loader !== "bedrock") || (nw.world === "import" && !nw.worldPath) || app.busy.create} onclick={create}>Create server</button>
      {:else}
        <button class="btn primary" disabled={!canImport || app.busy.import} onclick={doImport}>Import</button>
      {/if}
    {/snippet}
  </Modal>
{/if}

<style>
  .empty { padding: 32px; display: grid; gap: 8px; justify-items: start; color: var(--text-2); }
  .empty h3, .empty p { margin: 0; }
  .servers { display: grid; grid-template-columns: repeat(auto-fill, minmax(340px, 1fr)); gap: 12px; }
  .scard { padding: 14px 16px; display: grid; gap: 10px; cursor: pointer; transition: border-color .12s; }
  .scard:hover { border-color: #3a4150; }
  .block { --c: #666; width: 40px; height: 40px; border-radius: 9px; flex: none; display: grid; place-items: center; font-weight: 800; color: #fff; font-size: 17px;
    background: linear-gradient(160deg, color-mix(in srgb, var(--c) 92%, #fff) 0%, var(--c) 45%, color-mix(in srgb, var(--c) 70%, #000) 100%);
    box-shadow: inset 0 -4px 0 color-mix(in srgb, var(--c) 55%, #000), inset 0 2px 0 color-mix(in srgb, var(--c) 60%, #fff); text-shadow: 0 1px 0 rgba(0,0,0,.35); }
  .block.big { width: 52px; height: 52px; font-size: 22px; border-radius: 11px; }
  .block.sm { width: 32px; height: 32px; font-size: 14px; border-radius: 7px; }
  .sname { display: grid; min-width: 0; }
  .sname span { font-size: 12.5px; }
  .state { display: inline-flex; align-items: center; gap: 6px; font-size: 12.5px; color: var(--text-2); white-space: nowrap; }
  .job { display: flex; align-items: center; gap: 7px; font-size: 12.5px; color: var(--text-2); }
  .errline { margin: 0; font-size: 12.5px; color: var(--err); }
  .warnline { color: var(--warn) !important; }
  .who { margin: 0; font-size: 12.5px; color: var(--text-2); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .foot { min-height: 28px; }
  .small { font-size: 12.5px; }
  .tiny { font-size: 11.5px; }
  .detail-head { align-items: center; margin-bottom: 10px; }
  .detail-head h1 { font-size: 22px; }
  .titles p { margin: 2px 0 0; gap: 6px; flex-wrap: wrap; }
  .back { margin-right: 4px; }
  .addr { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; margin-bottom: 14px; font-size: 13px; }
  .chip { display: inline-flex; align-items: center; gap: 6px; height: 26px; padding: 0 9px; border-radius: 7px; border: 1px solid var(--line-strong); background: var(--bg-2); cursor: pointer; color: var(--text); }
  .chip:hover { border-color: #3d4453; }
  .chip :global(svg) { color: var(--text-3); }
  .notice { display: flex; align-items: center; gap: 10px; padding: 10px 12px 10px 14px; margin-bottom: 12px; border-radius: 10px; color: var(--text-2);
    background: color-mix(in srgb, var(--warn) 8%, var(--bg-2)); border: 1px solid color-mix(in srgb, var(--warn) 30%, var(--line)); }
  .notice :global(svg) { color: var(--warn); flex: none; }
  .notice > span:not(.spin) { flex: 1; }
  .notice.err { background: color-mix(in srgb, var(--err) 8%, var(--bg-2)); border-color: color-mix(in srgb, var(--err) 35%, var(--line)); }
  .notice.err :global(svg) { color: var(--err); }
  .notice.info { background: var(--bg-2); border-color: var(--line-strong); }
  .notice.info :global(svg) { color: var(--accent); }
  .tabs { display: flex; align-items: center; gap: 4px; border-bottom: 1px solid var(--line); margin-bottom: 16px; }
  .tabs > button { border: none; background: none; color: var(--text-2); padding: 9px 12px; cursor: pointer; border-bottom: 2px solid transparent; margin-bottom: -1px; display: inline-flex; gap: 7px; align-items: center; }
  .tabs > button:hover { color: var(--text); }
  .tabs > button.active { color: var(--text); border-bottom-color: var(--accent); }
  .tabs > button.active :global(svg) { color: var(--accent); }
  .console-card { overflow: hidden; display: grid; }
  .console { margin: 0; padding: 12px 14px; height: calc(100vh - 330px); min-height: 220px; overflow: auto; white-space: pre-wrap; word-break: break-word;
    background: #0a0c0f; color: #c5cad3; font-size: 12.5px; line-height: 1.55; }
  .console .tk { color: var(--accent-2); }
  .console .cmd { color: #8fb8ff; }
  .console .err { color: var(--err); }
  .console .warn { color: var(--warn); }
  .console .join { color: var(--ok); }
  .cmdline { display: flex; align-items: center; gap: 8px; padding: 8px 10px; border-top: 1px solid var(--line); background: var(--bg-2); }
  .cmdline input { border: none; background: transparent; box-shadow: none !important; height: 30px; padding: 0 4px; }
  .panel { padding: 16px 18px; display: grid; gap: 12px; align-content: start; }
  .panel h3 { margin: 0; font-size: 15px; display: flex; gap: 8px; align-items: baseline; }
  .panel p { margin: 0; }
  .narrow { max-width: 720px; }
  .pgrid { display: grid; grid-template-columns: repeat(auto-fill, minmax(330px, 1fr)); gap: 12px; align-items: start; }
  .prow { display: flex; align-items: center; gap: 9px; min-height: 32px; }
  .face { width: 24px; height: 24px; border-radius: 5px; display: grid; place-items: center; font-size: 11px; font-weight: 800; color: #fff; background: linear-gradient(160deg, #7a5a3a, #4e3824); flex: none; }
  .face.op { background: linear-gradient(160deg, #ff8f6b, #c8502b); }
  .face.ban { background: linear-gradient(160deg, #6e7686, #3d4350); }
  .reason { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; max-width: 160px; }
  .addrow { display: flex; gap: 8px; }
  .note { margin: 12px 2px 0; }
  .agrid { display: grid; grid-template-columns: 1fr 1.2fr; gap: 12px; align-items: start; }
  .arow, .brow { display: flex; align-items: center; gap: 10px; padding: 8px 6px 8px 12px; border-radius: 9px; background: var(--bg); border: 1px solid var(--line); }
  .arow.off { opacity: .6; }
  .aname { display: grid; min-width: 0; }
  .aname span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .hits { display: grid; gap: 6px; max-height: calc(100vh - 380px); overflow: auto; }
  .hits.packs { max-height: 240px; }
  .hit { display: flex; align-items: center; gap: 12px; padding: 10px 12px; border-radius: 9px; border: 1px solid var(--line); background: var(--bg); text-align: left; }
  .hit.pick { cursor: pointer; color: inherit; }
  .hit.pick.active { border-color: var(--accent); }
  .hit img, .hicon { width: 40px; height: 40px; border-radius: 8px; flex: none; object-fit: cover; }
  .hicon { display: grid; place-items: center; background: var(--bg-3); color: var(--text-3); }
  .htext { display: grid; gap: 2px; flex: 1; min-width: 0; }
  .htext .small { display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
  .bgrid { display: grid; grid-template-columns: 1fr 1.3fr; gap: 12px; align-items: start; }
  .sgrid { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; align-items: start; }
  .grid2 { display: grid; grid-template-columns: 1fr 1fr; gap: 10px; align-items: start; }
  .grid3 { display: grid; grid-template-columns: 1fr 1fr 1fr; gap: 10px; align-items: start; }
  .dim { opacity: .5; }
  .check { gap: 9px; font-size: 13.5px; color: var(--text-2); cursor: pointer; }
  .check input { width: 16px; height: 16px; accent-color: var(--accent); }
  .toggles { display: grid; grid-template-columns: 1fr 1fr; gap: 10px; }
  .memval { color: var(--text); margin-left: 4px; }
  input[type="range"] { accent-color: var(--accent); width: 100%; }
  details summary { cursor: pointer; color: var(--text-2); font-size: 13px; }
  .allprops { display: grid; grid-template-columns: auto 1fr; gap: 6px 10px; align-items: center; margin-top: 10px; max-height: 300px; overflow: auto; padding-right: 4px; }
  .allprops input { height: 28px; font-size: 12.5px; }
  .path { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text-2); }
  .danger-zone { padding-top: 10px; border-top: 1px solid var(--line); flex-wrap: wrap; }
  .err-text { color: var(--err); font-size: 12.5px; }
  .link { justify-self: start; }
  .seg { display: inline-flex; padding: 3px; gap: 3px; border-radius: 9px; background: var(--bg); border: 1px solid var(--line); justify-self: start; }
  .seg button { border: none; background: none; color: var(--text-2); padding: 5px 12px; border-radius: 6px; cursor: pointer; display: inline-flex; gap: 6px; align-items: center; font-size: 13px; }
  .seg button.active { background: var(--bg-3); color: var(--text); }
  .types { display: grid; grid-template-columns: repeat(auto-fill, minmax(190px, 1fr)); gap: 8px; }
  .types.imports { grid-template-columns: 1fr 1fr 1fr; }
  .type { display: flex; gap: 10px; align-items: flex-start; text-align: left; padding: 10px 12px; border-radius: 10px; border: 1px solid var(--line); background: var(--bg); cursor: pointer; color: inherit; }
  .type:hover { border-color: var(--line-strong); }
  .type.active { border-color: var(--accent); background: color-mix(in srgb, var(--accent) 7%, var(--bg)); }
  .tt { display: grid; gap: 2px; font-size: 12.5px; line-height: 1.35; }
  .tt b { font-size: 13.5px; }
  .ticon { width: 32px; height: 32px; border-radius: 8px; display: grid; place-items: center; background: var(--bg-3); color: var(--accent-2); flex: none; }
  .pickrow { padding: 8px 8px 8px 12px; border-radius: 9px; border: 1px dashed var(--line-strong); }
  .eula { align-items: flex-start; }
  .eula input { margin-top: 2px; }
</style>
