<script>
  import { onMount, onDestroy } from "svelte";
  import { app, act, toast } from "../lib/store.svelte.js";
  import { api, on } from "../lib/api.js";
  import { bytes, pct } from "../lib/format.js";
  import Icon from "../components/Icon.svelte";
  import Toggle from "../components/Toggle.svelte";
  import Modal from "../components/Modal.svelte";
  import ActionsEditor from "../components/ActionsEditor.svelte";
  import CodeEditor from "../components/CodeEditor.svelte";

  let bots = $state([]);
  let selected = $state(null); // bot id
  let tab = $state("overview");
  let showNew = $state(false);
  let newBot = $state({ mode: "create", name: "", url: "", branch: "", path: "" });

  // Detail state
  let identity = $state(null);
  let identityError = $state("");
  let manifest = $state(null);
  let savedManifest = $state("");
  let editIndex = $state(0); // selected command/function
  let code = $state({ text: "", saved: "", key: "", error: "" });
  let tokenInput = $state("");
  let newName = $state("");
  let entry = $state({ auto_start: false, token_env: "", start_command: "" });
  let logText = $state("");
  let logEl;
  let removeAsk = $state(false);

  const bot = $derived(bots.find((b) => b.id === selected));
  const usage = $derived(app.overview?.services.find((s) => s.id === `bot:${selected}`));
  const dirty = $derived(manifest && JSON.stringify($state.snapshot(manifest)) !== savedManifest);
  const items = $derived(manifest ? (tab === "commands" ? manifest.commands : manifest.functions) : []);
  const item = $derived(items?.[editIndex]);
  const needsMessageContent = $derived(manifest?.functions.some((f) => f.enabled && f.event === "message"));
  const needsMembers = $derived(manifest?.functions.some((f) => f.enabled && (f.event === "member_join" || f.event === "member_leave")));

  const stateLabel = { connected: "Online", starting: "Connecting…", running: "Running", stopped: "Stopped", error: "Problem", no_token: "Needs token" };
  const events = [
    ["message", "A message is sent"],
    ["member_join", "Someone joins the server"],
    ["member_leave", "Someone leaves the server"],
    ["reaction_add", "Someone adds a reaction"],
    ["interval", "Every few minutes"],
    ["ready", "The bot starts"],
  ];
  const optionKinds = ["string", "integer", "number", "boolean", "user", "role", "channel"];

  async function loadBots() {
    bots = await api.bots().catch(() => bots);
  }
  let timer;
  let unlisten;
  onMount(async () => {
    loadBots();
    timer = setInterval(() => document.visibilityState === "visible" && loadBots(), 3000);
    unlisten = await on("changed", loadBots);
  });
  onDestroy(() => {
    clearInterval(timer);
    unlisten?.();
  });

  async function open(id) {
    selected = id;
    tab = "overview";
    identity = null;
    identityError = "";
    manifest = null;
    editIndex = 0;
    const b = bots.find((x) => x.id === id);
    entry = { auto_start: b.auto_start, token_env: b.token_env ?? "", start_command: b.start_command ?? "" };
    if (b.kind === "tomacord") {
      manifest = await api.botManifest(id);
      savedManifest = JSON.stringify(manifest);
    }
    if (b.has_token) loadIdentity();
  }
  async function loadIdentity() {
    try {
      identity = await api.botIdentity(selected);
      newName = identity.username;
      identityError = "";
    } catch (e) {
      identityError = String(e);
    }
  }

  async function createBot() {
    const n = newBot;
    let id;
    if (n.mode === "create") id = await act("newbot", () => api.botCreate(n.name), "Bot created. Add its token to bring it online.");
    else if (n.mode === "folder") id = await act("newbot", () => api.botImportFolder(n.path, n.name), "Bot folder added");
    else if (n.mode === "git") id = await act("newbot", () => api.botImportGit(n.url, n.branch, n.name), "Bot cloned");
    else id = await act("newbot", () => api.botImportFile(n.path), "Bot imported");
    showNew = false;
    newBot = { mode: "create", name: "", url: "", branch: "", path: "" };
    await loadBots();
    if (id) open(id);
  }
  async function pickNewPath() {
    const p = newBot.mode === "folder" ? await api.pickFolder() : await api.pickFile("TomaCord bot", ["tomacord"]);
    if (p) newBot.path = p;
  }

  const startStop = (b) =>
    b.running
      ? act(`bot-${b.id}`, () => api.botStop(b.id), `${b.name} stopped`).then(loadBots)
      : act(`bot-${b.id}`, () => api.botStart(b.id), `${b.name} is starting`).then(loadBots);

  async function saveToken() {
    identity = await act("token", () => api.botSetToken(selected, tokenInput), (i) => `Connected to ${i.username}. Token saved in Windows Credential Manager.`);
    newName = identity.username;
    tokenInput = "";
    loadBots();
  }
  async function saveName() {
    identity = await act("identity", () => api.botSetIdentity(selected, newName, null), "Name updated");
  }
  async function changeAvatar() {
    const p = await api.pickFile("Images", ["png", "jpg", "jpeg", "gif", "webp"]);
    if (p) identity = await act("identity", () => api.botSetIdentity(selected, null, p), "Avatar updated");
  }
  async function saveEntry() {
    await act("entry", () => api.botUpdate(selected, entry.auto_start, entry.token_env, entry.start_command), "Saved");
    loadBots();
  }
  async function saveManifest() {
    const m = await act("manifest", () => api.botSaveManifest(selected, $state.snapshot(manifest)), bot?.running ? "Saved. Restarting the bot to apply…" : "Saved");
    manifest = m;
    savedManifest = JSON.stringify(m);
    if (item?.mode === "code") loadCode();
  }

  function addItem() {
    if (tab === "commands") {
      let n = 1;
      while (manifest.commands.some((c) => c.name === `command${n}`)) n++;
      manifest.commands.push({ name: `command${n}`, description: "Describe what it does", options: [], mode: "simple", enabled: true,
        actions: [{ type: "reply", content: "Hi {user}!", embed: null, ephemeral: false, channel_id: "", role_id: "", target: "", emoji: "" }] });
      editIndex = manifest.commands.length - 1;
    } else {
      let n = 1;
      while (manifest.functions.some((f) => f.name === `function-${n}`)) n++;
      manifest.functions.push({ name: `function-${n}`, event: "message", mode: "simple", enabled: true, contains: "", interval_minutes: 60, channel_id: "", actions: [] });
      editIndex = manifest.functions.length - 1;
    }
  }
  function removeItem() {
    items.splice(editIndex, 1);
    editIndex = Math.max(0, editIndex - 1);
  }

  async function loadCode() {
    if (!item || item.mode !== "code") return;
    const group = tab;
    const key = `${selected}/${group}/${item.name}`;
    try {
      const text = await api.botCode(selected, group, item.name);
      code = { text, saved: text, key, error: "" };
    } catch (e) {
      code = { text: "", saved: "", key, error: String(e) };
    }
  }
  $effect(() => {
    if (item?.mode === "code" && code.key !== `${selected}/${tab}/${item.name}`) loadCode();
  });
  async function saveCode() {
    await act("code", () => api.botSaveCode(selected, tab, item.name, code.text), bot?.running ? "Code saved. Restarting the bot…" : "Code saved");
    code.saved = code.text;
  }

  async function loadLog() {
    logText = await api.logTail(`bot-${selected}.log`, 400).catch((e) => String(e));
    requestAnimationFrame(() => logEl && (logEl.scrollTop = logEl.scrollHeight));
  }
  let logTimer;
  $effect(() => {
    clearInterval(logTimer);
    if (tab === "logs" && selected) {
      loadLog();
      logTimer = setInterval(loadLog, 2000);
    }
    return () => clearInterval(logTimer);
  });

  async function exportBot() {
    const path = await act("export", () => api.botExport(selected));
    if (path) toast(`Exported to ${path}. The token isn't included.`, "ok");
  }
  async function removeBot(deleteFiles) {
    await act("remove", () => api.botRemove(selected, deleteFiles), "Bot removed");
    removeAsk = false;
    selected = null;
    loadBots();
  }
  function switchTab(t) {
    tab = t;
    editIndex = 0;
  }
</script>

<div class="page">
  {#if !selected}
    <div class="page-head">
      <div>
        <h1>TomaCord</h1>
        <p>Create, import and run Discord bots. Tokens are kept in Windows Credential Manager.</p>
      </div>
      <div class="spacer"></div>
      <button class="btn primary" onclick={() => (showNew = true)}><Icon name="plus" size={15} /> New bot</button>
    </div>

    {#if !app.components.find((c) => c.kind === "node")?.installed.length}
      <div class="notice"><Icon name="alert" size={16} /><span>Bots run on Node.js, which isn't installed yet.</span>
        <button class="btn sm" onclick={() => (app.view = "components")}>Install from Components</button></div>
    {/if}

    {#if !bots.length}
      <div class="card empty">
        <Icon name="bot" size={32} />
        <h3>No bots yet</h3>
        <p class="muted">Start from a template with a /ping command, or bring in a bot you already have: a folder, a Git repository, or a .tomacord file.</p>
        <button class="btn primary" onclick={() => (showNew = true)}><Icon name="plus" size={15} /> New bot</button>
      </div>
    {/if}

    <div class="bots">
      {#each bots as b (b.id)}
        {@const u = app.overview?.services.find((s) => s.id === `bot:${b.id}`)}
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
        <div class="card botcard" onclick={() => open(b.id)}>
          <div class="row">
            <div class="avatar">{b.name.slice(0, 1).toUpperCase()}</div>
            <div class="bname">
              <b>{b.name}</b>
              <span class="faint">{b.kind === "tomacord" ? `${b.commands} command${b.commands === 1 ? "" : "s"} · ${b.functions} function${b.functions === 1 ? "" : "s"}` : `Node project · ${b.start_command || b.detected_start || "no start command"}`}</span>
            </div>
            <span class="spacer"></span>
            <span class="state {b.state}"><span class="dot" class:on={b.state === "connected" || b.state === "running"}></span>{stateLabel[b.state] ?? b.state}</span>
          </div>
          {#if b.detail && b.state !== "connected"}<p class="detail">{b.detail}</p>{/if}
          <div class="row foot">
            <span class="faint small">{b.running && u ? `${pct(u.cpu)} CPU · ${bytes(u.memory)}` : b.auto_start ? "Starts with Start all" : ""}</span>
            <span class="spacer"></span>
            <button class="btn sm" disabled={app.busy[`bot-${b.id}`] || !b.has_token} onclick={(e) => { e.stopPropagation(); startStop(b); }}>
              {#if app.busy[`bot-${b.id}`]}<span class="spin"><Icon name="refresh" size={13} /></span>{:else}<Icon name={b.running ? "stop" : "play"} size={13} />{/if}
              {b.running ? "Stop" : "Start"}
            </button>
          </div>
        </div>
      {/each}
    </div>
  {:else if bot}
    <div class="page-head detail-head">
      <button class="btn ghost back" onclick={() => (selected = null)}>← Bots</button>
      <div class="avatar big">
        {#if identity?.avatar_url}<img src={identity.avatar_url} alt="" />{:else}{bot.name.slice(0, 1).toUpperCase()}{/if}
      </div>
      <div>
        <h1>{bot.name}</h1>
        <p class="row"><span class="state {bot.state}"><span class="dot" class:on={bot.state === "connected" || bot.state === "running"}></span>{stateLabel[bot.state] ?? bot.state}{bot.state === "connected" ? ` as ${bot.detail}` : ""}</span>
          {#if usage?.running}<span class="faint">· {pct(usage.cpu)} CPU · {bytes(usage.memory)}</span>{/if}</p>
      </div>
      <div class="spacer"></div>
      {#if bot.running}
        <button class="btn" disabled={app.busy[`bot-${bot.id}`]} onclick={() => act(`bot-${bot.id}`, () => api.botRestart(bot.id), "Restarting").then(loadBots)}><Icon name="restart" size={14} /> Restart</button>
      {/if}
      <button class="btn" class:primary={!bot.running} disabled={app.busy[`bot-${bot.id}`] || !bot.has_token} onclick={() => startStop(bot)}>
        <Icon name={bot.running ? "stop" : "play"} size={14} /> {bot.running ? "Stop" : "Start"}
      </button>
    </div>

    {#if bot.state === "error"}<div class="notice err"><Icon name="alert" size={16} /><span>{bot.detail}</span></div>{/if}

    <div class="tabs">
      {#each bot.kind === "tomacord" ? [["overview", "Overview"], ["commands", "Commands"], ["functions", "Functions"], ["logs", "Logs"]] : [["overview", "Overview"], ["logs", "Logs"]] as [t, label]}
        <button class:active={tab === t} onclick={() => switchTab(t)}>{label}
          {#if t === "commands" && manifest}<span class="count">{manifest.commands.length}</span>{/if}
          {#if t === "functions" && manifest}<span class="count">{manifest.functions.length}</span>{/if}
        </button>
      {/each}
      <span class="spacer"></span>
      {#if dirty && (tab === "commands" || tab === "functions" || tab === "overview")}
        <span class="faint small">Unsaved changes</span>
        <button class="btn sm ghost" onclick={() => (manifest = JSON.parse(savedManifest))}>Discard</button>
        <button class="btn sm primary" disabled={app.busy.manifest} onclick={saveManifest}>Save{bot.running ? " & restart" : ""}</button>
      {/if}
    </div>

    {#if tab === "overview"}
      <div class="ov">
        <div class="card panel">
          <h3>Discord account</h3>
          {#if !bot.has_token}
            <p class="muted">Create an application at the <a href="#top" onclick={(e) => { e.preventDefault(); api.openUrl("https://discord.com/developers/applications"); }}>Discord Developer Portal</a>, open <b>Bot</b>, click <b>Reset Token</b>, and paste it here.</p>
          {:else if identity}
            <div class="ident">
              <div class="avatar big">{#if identity.avatar_url}<img src={identity.avatar_url} alt="" />{:else}{identity.username.slice(0, 1).toUpperCase()}{/if}</div>
              <div class="grow">
                <label class="field">Name
                  <div class="row"><input bind:value={newName} maxlength="32" />
                    <button class="btn" disabled={app.busy.identity || !newName.trim() || newName === identity.username} onclick={saveName}>Rename</button></div>
                  <small class="faint">Discord allows about two name changes per hour.</small>
                </label>
                <div class="row"><button class="btn sm" disabled={app.busy.identity} onclick={changeAvatar}><Icon name="upload" size={13} /> Change avatar</button>
                  <button class="btn sm" onclick={() => api.openUrl(identity.invite_url)}><Icon name="plus" size={13} /> Invite to a server</button>
                  <button class="btn sm ghost" onclick={() => api.openUrl(identity.developer_portal_url)}><Icon name="external" size={13} /> Developer Portal</button></div>
              </div>
            </div>
            {#if (needsMessageContent && !identity.intent_message_content) || (needsMembers && !identity.intent_members)}
              <div class="notice"><Icon name="alert" size={16} /><span>
                This bot's functions need the <b>{[needsMessageContent && !identity.intent_message_content && "Message Content", needsMembers && !identity.intent_members && "Server Members"].filter(Boolean).join(" and ")}</b>
                intent. Turn it on under Developer Portal → Bot → Privileged Gateway Intents, then restart the bot.</span></div>
            {/if}
          {:else if identityError}
            <p class="err-text">{identityError}</p>
          {:else}
            <p class="faint">Loading…</p>
          {/if}
          <label class="field">{bot.has_token ? "Replace token" : "Bot token"}
            <div class="row"><input type="password" autocomplete="off" bind:value={tokenInput} placeholder="Paste the bot token" />
              <button class="btn primary" disabled={!tokenInput.trim() || app.busy.token} onclick={saveToken}>{app.busy.token ? "Checking…" : "Save"}</button></div>
            <small class="faint">Checked with Discord, then stored in Windows Credential Manager. It's never written to a file or included in exports.</small>
          </label>
        </div>

        <div class="card panel">
          <h3>Running</h3>
          <div class="row line"><span>Start with “Start all”</span><span class="spacer"></span>
            <Toggle checked={entry.auto_start} label="Start with Start all" onchange={(v) => { entry.auto_start = v; saveEntry(); }} /></div>
          {#if bot.kind === "project"}
            <label class="field">Start command
              <div class="row"><input bind:value={entry.start_command} placeholder={bot.detected_start ? `auto: ${bot.detected_start}` : "e.g. node index.js"} /></div></label>
            <label class="field">Token variable
              <input bind:value={entry.token_env} placeholder="e.g. TOKEN or BOT_TOKEN" />
              <small class="faint">The token is always in <code>DISCORD_TOKEN</code>; set this if the bot reads a different variable. Remove the token from any .env file once it's here.</small></label>
            <div class="row"><span class="spacer"></span><button class="btn sm" onclick={saveEntry}>Save</button></div>
          {:else if manifest}
            <div class="grid2">
              <label class="field">Status
                <select bind:value={manifest.presence.status}><option value="online">Online</option><option value="idle">Idle</option><option value="dnd">Do not disturb</option><option value="invisible">Invisible</option></select></label>
              <label class="field">Activity
                <select bind:value={manifest.presence.activity_type}>{#each ["Playing", "Listening", "Watching", "Competing", "Custom"] as a}<option value={a}>{a}</option>{/each}</select></label>
            </div>
            <label class="field">Activity text <input bind:value={manifest.presence.activity_text} placeholder="e.g. with slash commands" /></label>
            <label class="field">Test server ID <span class="faint">(optional)</span>
              <input bind:value={manifest.dev_guild_id} placeholder="Right-click your server → Copy Server ID" />
              <small class="faint">Commands appear in this server immediately. Leave empty to register them everywhere the bot is.</small></label>
          {/if}
          <div class="row folder">
            <span class="mono faint small selectable" title={bot.path}>{bot.path}</span><span class="spacer"></span>
            <button class="icon-btn" title="Open folder" onclick={() => api.openPath(bot.path)}><Icon name="folder" size={15} /></button>
          </div>
          <div class="row">
            {#if bot.kind === "tomacord"}<button class="btn sm" onclick={exportBot}><Icon name="download" size={13} /> Export .tomacord</button>{/if}
            <span class="spacer"></span>
            <button class="btn sm danger" onclick={() => (removeAsk = true)}><Icon name="trash" size={13} /> Remove bot</button>
          </div>
        </div>
      </div>
    {:else if tab === "commands" || tab === "functions"}
      <div class="editor-wrap">
        <div class="list">
          {#each items as it, i}
            <button class:active={i === editIndex} class:off={!it.enabled} onclick={() => (editIndex = i)}>
              <span class="mono">{tab === "commands" ? `/${it.name}` : it.name}</span>
              <span class="faint small">{tab === "commands" ? it.description : events.find((e) => e[0] === it.event)?.[1]}</span>
              {#if it.mode === "code"}<span class="tag"><Icon name="code" size={11} /></span>{/if}
            </button>
          {/each}
          <button class="btn sm add" onclick={addItem}><Icon name="plus" size={13} /> {tab === "commands" ? "New command" : "New function"}</button>
        </div>

        {#if item}
          <div class="card edit">
            <div class="row">
              {#if tab === "commands"}
                <label class="field grow">Command <div class="slash"><span>/</span><input bind:value={item.name} maxlength="32" /></div></label>
                <label class="field grow2">Description <input bind:value={item.description} maxlength="100" /></label>
              {:else}
                <label class="field grow">Name <input bind:value={item.name} /></label>
                <label class="field grow2">When
                  <select bind:value={item.event}>{#each events as [e, label]}<option value={e}>{label}</option>{/each}</select></label>
              {/if}
              <label class="field"><span>Enabled</span><Toggle checked={item.enabled} label="Enabled" onchange={(v) => (item.enabled = v)} /></label>
            </div>

            {#if tab === "functions" && item.event === "message"}
              <label class="field">Only when the message contains <span class="faint">(optional, any case)</span><input bind:value={item.contains} placeholder="e.g. good morning" /></label>
            {/if}
            {#if tab === "functions" && item.event === "interval"}
              <div class="grid2">
                <label class="field">Every (minutes)<input type="number" min="1" bind:value={item.interval_minutes} /></label>
                <label class="field">Channel ID for messages<input bind:value={item.channel_id} placeholder="Right-click channel → Copy Channel ID" /></label>
              </div>
            {/if}
            {#if tab === "functions" && (item.event === "member_join" || item.event === "member_leave")}
              <label class="field">Channel ID for messages <span class="faint">(optional)</span><input bind:value={item.channel_id} placeholder="empty = the server's system channel" /></label>
            {/if}

            {#if tab === "commands"}
              <div class="opts">
                <div class="row"><b class="small">Options</b><span class="faint small">Inputs people fill in after the command name</span><span class="spacer"></span>
                  <button class="btn sm ghost" onclick={() => item.options.push({ name: `option${item.options.length + 1}`, description: "", kind: "string", required: false })}><Icon name="plus" size={12} /> Add option</button></div>
                {#each item.options as o, oi}
                  <div class="optrow">
                    <input bind:value={o.name} placeholder="name" />
                    <select bind:value={o.kind}>{#each optionKinds as k}<option value={k}>{k}</option>{/each}</select>
                    <input bind:value={o.description} placeholder="description" />
                    <label class="row small req"><input type="checkbox" bind:checked={o.required} /> required</label>
                    <button class="icon-btn" title="Remove option" onclick={() => item.options.splice(oi, 1)}><Icon name="x" size={13} /></button>
                  </div>
                {/each}
              </div>
            {/if}

            <div class="mode">
              <button class:active={item.mode === "simple"} onclick={() => (item.mode = "simple")}><Icon name="zap" size={13} /> Actions</button>
              <button class:active={item.mode === "code"} onclick={() => (item.mode = "code")}><Icon name="code" size={13} /> Code</button>
            </div>

            {#if item.mode === "simple"}
              <ActionsEditor bind:actions={item.actions} context={tab === "commands" ? "command" : item.event} userOptions={tab === "commands" ? item.options.filter((o) => o.kind === "user").map((o) => o.name) : []} />
              <details class="vars">
                <summary>Placeholders you can use in messages</summary>
                <code>{"{user}"}</code> mention · <code>{"{user.name}"}</code> · <code>{"{user.id}"}</code> · <code>{"{server}"}</code> · <code>{"{server.members}"}</code> ·
                <code>{"{channel}"}</code> · <code>{"{message}"}</code> · <code>{"{date}"}</code> · <code>{"{time}"}</code>{#if tab === "commands"} · <code>{"{option.NAME}"}</code> for each option{/if}
              </details>
            {:else if savedManifest && !JSON.parse(savedManifest)[tab].some((x) => x.name === item.name && x.mode === "code")}
              <div class="notice"><Icon name="code" size={16} /><span>Save to create <span class="mono">{tab}/{item.name}.js</span> from a starter template, then edit it here.</span>
                <button class="btn sm primary" onclick={saveManifest}>Save</button></div>
            {:else}
              <div class="row codebar"><span class="mono faint small">{tab}/{item.name}.js</span><span class="spacer"></span>
                {#if code.text !== code.saved}<span class="faint small">Unsaved · Ctrl+S</span>{/if}
                <button class="btn sm primary" disabled={code.text === code.saved || app.busy.code} onclick={saveCode}>Save code</button></div>
              {#if code.error}<p class="err-text">{code.error}</p>{:else}
                <div class="code"><CodeEditor value={code.text} key={code.key} onchange={(t) => (code.text = t)} onsave={saveCode} /></div>
              {/if}
              <p class="faint small">Gets <code>{tab === "commands" ? "(interaction, ctx)" : "(…event args, ctx)"}</code>. <code>ctx</code> has <code>client</code>, <code>discord</code> (discord.js), <code>store.get/set</code> (kept in data.json), <code>render</code> and <code>log</code>.</p>
            {/if}

            <div class="row"><span class="spacer"></span><button class="btn sm danger" onclick={removeItem}><Icon name="trash" size={13} /> Delete {tab === "commands" ? "command" : "function"}</button></div>
          </div>
        {:else}
          <div class="card edit empty-edit"><p class="muted">No {tab} yet.</p><button class="btn primary sm" onclick={addItem}><Icon name="plus" size={13} /> Add one</button></div>
        {/if}
      </div>
    {:else if tab === "logs"}
      <pre class="card log selectable" bind:this={logEl}>{logText || "No output yet."}</pre>
    {/if}
  {/if}
</div>

{#if showNew}
  <Modal title="New bot" onclose={() => (showNew = false)} width={520}>
    <div class="seg">
      {#each [["create", "Create"], ["folder", "Folder"], ["git", "Git"], ["file", ".tomacord file"]] as [m, label]}
        <button class:active={newBot.mode === m} onclick={() => { newBot.mode = m; newBot.path = ""; }}>{label}</button>
      {/each}
    </div>
    {#if newBot.mode === "create"}
      <label class="field">Bot name <input bind:value={newBot.name} placeholder="My Bot" /></label>
      <p class="faint small" style="margin:0">Starts with /ping and /hello commands and a welcome function you can switch on.</p>
    {:else if newBot.mode === "git"}
      <label class="field">Repository URL <input bind:value={newBot.url} placeholder="https://github.com/you/your-bot.git" /></label>
      <div class="grid2">
        <label class="field">Branch <span class="faint">(optional)</span><input bind:value={newBot.branch} /></label>
        <label class="field">Name <span class="faint">(optional)</span><input bind:value={newBot.name} /></label>
      </div>
    {:else}
      <label class="field">{newBot.mode === "folder" ? "Bot folder" : "Export file"}
        <div class="row"><input bind:value={newBot.path} placeholder={newBot.mode === "folder" ? "A folder with tomacord.json, or a Node.js bot with package.json" : "something.tomacord"} />
          <button class="btn" onclick={pickNewPath}><Icon name="folder" size={14} /> Browse</button></div>
        {#if newBot.mode === "folder"}<small class="faint">The folder stays where it is; Tomahawk runs it in place.</small>{/if}
      </label>
      {#if newBot.mode === "folder"}<label class="field">Name <span class="faint">(optional)</span><input bind:value={newBot.name} /></label>{/if}
    {/if}
    {#snippet footer()}
      <button class="btn ghost" onclick={() => (showNew = false)}>Cancel</button>
      <button class="btn primary" disabled={app.busy.newbot || (newBot.mode === "create" ? !newBot.name.trim() : newBot.mode === "git" ? !newBot.url.trim() : !newBot.path.trim())} onclick={createBot}>
        {app.busy.newbot ? "Working…" : newBot.mode === "create" ? "Create bot" : "Add bot"}
      </button>
    {/snippet}
  </Modal>
{/if}

{#if removeAsk && bot}
  <Modal title="Remove {bot.name}?" onclose={() => (removeAsk = false)}>
    <p class="muted" style="margin:0">The bot stops, and its token is deleted from Credential Manager. The bot keeps its Discord account and servers.</p>
    {#snippet footer()}
      <button class="btn ghost" onclick={() => (removeAsk = false)}>Cancel</button>
      <button class="btn" onclick={() => removeBot(false)}>Remove, keep files</button>
      {#if bot.path.includes("\\bots\\") || bot.path.includes("/bots/")}
        <button class="btn danger" onclick={() => removeBot(true)}><Icon name="trash" size={13} /> Remove and recycle files</button>
      {/if}
    {/snippet}
  </Modal>
{/if}

<style>
  .notice { display: flex; align-items: center; gap: 10px; padding: 10px 12px 10px 14px; margin-bottom: 12px; border-radius: 10px; color: var(--text-2);
    background: color-mix(in srgb, var(--warn) 8%, var(--bg-2)); border: 1px solid color-mix(in srgb, var(--warn) 30%, var(--line)); }
  .notice :global(svg) { color: var(--warn); flex: none; }
  .notice span { flex: 1; }
  .notice.err { background: color-mix(in srgb, var(--err) 8%, var(--bg-2)); border-color: color-mix(in srgb, var(--err) 35%, var(--line)); }
  .notice.err :global(svg) { color: var(--err); }
  .empty { padding: 32px; display: grid; gap: 8px; justify-items: start; color: var(--text-2); }
  .empty h3, .empty p { margin: 0; }
  .bots { display: grid; grid-template-columns: repeat(auto-fill, minmax(330px, 1fr)); gap: 12px; }
  .botcard { padding: 14px 16px; display: grid; gap: 10px; cursor: pointer; transition: border-color .12s; }
  .botcard:hover { border-color: #3a4150; }
  .avatar { width: 40px; height: 40px; border-radius: 50%; background: linear-gradient(135deg, #5865f2, #7983f5); display: grid; place-items: center; font-weight: 700; flex: none; overflow: hidden; color: #fff; }
  .avatar.big { width: 52px; height: 52px; font-size: 20px; }
  .avatar img { width: 100%; height: 100%; object-fit: cover; }
  .bname { display: grid; min-width: 0; }
  .bname span { font-size: 12.5px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .state { display: inline-flex; align-items: center; gap: 6px; font-size: 12.5px; color: var(--text-2); white-space: nowrap; }
  .state.error, .state.no_token { color: var(--warn); }
  .detail { margin: 0; font-size: 12.5px; color: var(--text-3); }
  .foot { min-height: 28px; }
  .small { font-size: 12.5px; }
  .detail-head { align-items: center; }
  .detail-head h1 { font-size: 22px; }
  .detail-head p { margin: 2px 0 0; gap: 6px; }
  .back { margin-right: 4px; }
  .tabs { display: flex; align-items: center; gap: 4px; border-bottom: 1px solid var(--line); margin-bottom: 16px; }
  .tabs > button { border: none; background: none; color: var(--text-2); padding: 9px 12px; cursor: pointer; border-bottom: 2px solid transparent; margin-bottom: -1px; display: inline-flex; gap: 6px; align-items: center; }
  .tabs > button:hover { color: var(--text); }
  .tabs > button.active { color: var(--text); border-bottom-color: var(--accent); }
  .count { font-size: 11px; color: var(--text-3); }
  .ov { display: grid; grid-template-columns: 1.2fr 1fr; gap: 12px; align-items: start; }
  .panel { padding: 16px 18px; display: grid; gap: 14px; }
  .panel h3 { margin: 0; font-size: 15px; }
  .panel p { margin: 0; }
  .ident { display: flex; gap: 16px; align-items: flex-start; }
  .grow { flex: 1; display: grid; gap: 10px; }
  .field { display: grid; gap: 5px; font-size: 13px; color: var(--text-2); }
  .field small { font-size: 12px; }
  .grid2 { display: grid; grid-template-columns: 1fr 1fr; gap: 10px; }
  .line { font-size: 13px; color: var(--text-2); }
  .folder { padding-top: 8px; border-top: 1px solid var(--line); min-width: 0; }
  .folder .mono { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .err-text { color: var(--err); font-size: 13px; }
  .editor-wrap { display: grid; grid-template-columns: 240px 1fr; gap: 14px; align-items: start; }
  .list { display: grid; gap: 3px; }
  .list > button:not(.add) { display: grid; grid-template-columns: 1fr auto; text-align: left; gap: 1px 6px; padding: 8px 10px; border-radius: 8px; border: 1px solid transparent; background: none; color: var(--text); cursor: pointer; }
  .list > button:not(.add) .small { grid-column: 1; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .list > button:not(.add):hover { background: var(--bg-2); }
  .list > button.active { background: var(--bg-3); border-color: var(--line-strong); }
  .list > button.off { opacity: .5; }
  .tag { grid-row: 1 / 3; grid-column: 2; align-self: center; color: var(--accent-2); }
  .add { justify-self: start; margin-top: 6px; }
  .edit { padding: 16px 18px; display: grid; gap: 14px; }
  .edit > .row { align-items: flex-end; gap: 12px; }
  .grow { flex: 1; }
  .grow2 { flex: 2; }
  .slash { display: flex; align-items: center; background: var(--bg); border: 1px solid var(--line-strong); border-radius: 8px; padding-left: 10px; }
  .slash span { color: var(--text-3); }
  .slash input { border: none; box-shadow: none !important; padding-left: 2px; }
  .opts { display: grid; gap: 6px; }
  .optrow { display: grid; grid-template-columns: 140px 110px 1fr auto auto; gap: 8px; align-items: center; }
  .optrow input, .optrow select { height: 30px; font-size: 13px; }
  .req { gap: 5px; color: var(--text-2); white-space: nowrap; }
  .mode, .seg { display: inline-flex; padding: 3px; gap: 3px; border-radius: 9px; background: var(--bg); border: 1px solid var(--line); justify-self: start; }
  .mode button, .seg button { border: none; background: none; color: var(--text-2); padding: 5px 12px; border-radius: 6px; cursor: pointer; display: inline-flex; gap: 6px; align-items: center; font-size: 13px; }
  .mode button.active, .seg button.active { background: var(--bg-3); color: var(--text); }
  .vars { font-size: 12.5px; color: var(--text-3); line-height: 1.9; }
  .vars summary { cursor: pointer; color: var(--text-2); }
  .codebar { min-height: 28px; }
  .code { height: 360px; }
  .empty-edit { justify-items: start; }
  .log { margin: 0; padding: 14px 16px; height: calc(100vh - 250px); overflow: auto; white-space: pre-wrap; word-break: break-all; color: var(--text-2); font-family: "Cascadia Mono", Consolas, monospace; font-size: 12.5px; }
</style>
