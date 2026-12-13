<script>
  // Edits a list of simple actions (reply, send, dm, add/remove role, react).
  import Icon from "./Icon.svelte";
  import Toggle from "./Toggle.svelte";

  let { actions = $bindable([]), context = "command", userOptions = [] } = $props();

  const kinds = [
    ["reply", "Reply"],
    ["send", "Send to channel"],
    ["dm", "Direct message"],
    ["add_role", "Add role"],
    ["remove_role", "Remove role"],
    ["react", "React with emoji"],
  ];
  const blank = (type) => ({ type, content: "", embed: null, ephemeral: false, channel_id: "", role_id: "", target: "", emoji: "" });
  const add = (type) => (actions = [...actions, blank(type)]);
  const remove = (i) => (actions = actions.filter((_, j) => j !== i));
  const move = (i, d) => {
    const a = [...actions];
    [a[i], a[i + d]] = [a[i + d], a[i]];
    actions = a;
  };
  const toggleEmbed = (a) => (a.embed = a.embed ? null : { title: "", description: "", color: "#ff6a3d", footer: "", image_url: "" });
</script>

<div class="actions">
  {#each actions as a, i}
    <div class="act">
      <div class="row head">
        <span class="num">{i + 1}</span>
        <select bind:value={a.type}>{#each kinds as [k, label]}<option value={k}>{label}</option>{/each}</select>
        <span class="spacer"></span>
        <button class="icon-btn" title="Move up" disabled={i === 0} onclick={() => move(i, -1)}>↑</button>
        <button class="icon-btn" title="Move down" disabled={i === actions.length - 1} onclick={() => move(i, 1)}>↓</button>
        <button class="icon-btn" title="Remove" onclick={() => remove(i)}><Icon name="trash" size={14} /></button>
      </div>

      {#if ["reply", "send", "dm"].includes(a.type)}
        {#if a.type === "send"}
          <label class="field">Channel ID <input bind:value={a.channel_id} placeholder={context === "command" ? "empty = this channel" : "empty = the function's channel / server's system channel"} /></label>
        {/if}
        {#if a.type === "dm" && userOptions.length}
          <label class="field">Send to
            <select bind:value={a.target}><option value="">The person who used it</option>{#each userOptions as o}<option value={o}>Option “{o}”</option>{/each}</select></label>
        {/if}
        <label class="field">Message <textarea rows="2" bind:value={a.content} placeholder={"Hi {user}! Placeholders like {user.name} and {server} are filled in."}></textarea></label>
        <div class="row opts">
          <button class="btn sm ghost" onclick={() => toggleEmbed(a)}>{a.embed ? "Remove embed" : "+ Embed"}</button>
          {#if a.type === "reply" && context === "command"}
            <span class="spacer"></span><span class="faint">Only visible to them</span><Toggle checked={a.ephemeral} label="Ephemeral" onchange={(v) => (a.ephemeral = v)} />
          {/if}
        </div>
        {#if a.embed}
          <div class="embed" style="border-left-color:{a.embed.color || '#ff6a3d'}">
            <div class="grid2">
              <label class="field">Title <input bind:value={a.embed.title} /></label>
              <label class="field">Color <input type="color" bind:value={a.embed.color} class="color" /></label>
            </div>
            <label class="field">Description <textarea rows="3" bind:value={a.embed.description}></textarea></label>
            <div class="grid2">
              <label class="field">Footer <input bind:value={a.embed.footer} /></label>
              <label class="field">Image URL <input bind:value={a.embed.image_url} placeholder="https://…" /></label>
            </div>
          </div>
        {/if}
      {:else if a.type === "add_role" || a.type === "remove_role"}
        <div class="grid2">
          <label class="field">Role ID <input bind:value={a.role_id} placeholder="Right-click role → Copy Role ID" /></label>
          <label class="field">Member
            <select bind:value={a.target}><option value="">The person who triggered it</option>{#each userOptions as o}<option value={o}>Option “{o}”</option>{/each}</select></label>
        </div>
        <small class="faint">The bot's own role must be above this role in Server Settings → Roles.</small>
      {:else if a.type === "react"}
        <label class="field">Emoji <input bind:value={a.emoji} placeholder="👋 or <:name:id>" /></label>
        {#if context === "command"}<small class="faint">Reactions only apply to messages (functions on the message event).</small>{/if}
      {/if}
    </div>
  {/each}

  <div class="row add">
    {#each kinds.slice(0, 3) as [k, label]}<button class="btn sm" onclick={() => add(k)}><Icon name="plus" size={12} /> {label}</button>{/each}
    <select class="more" value="" onchange={(e) => { if (e.currentTarget.value) add(e.currentTarget.value); e.currentTarget.value = ""; }}>
      <option value="">More…</option>{#each kinds.slice(3) as [k, label]}<option value={k}>{label}</option>{/each}
    </select>
  </div>
</div>

<style>
  .actions { display: grid; gap: 8px; }
  .act { display: grid; gap: 8px; padding: 10px 12px; border-radius: 10px; background: var(--bg); border: 1px solid var(--line); }
  .head select { width: 190px; height: 30px; }
  .num { width: 20px; height: 20px; border-radius: 50%; background: var(--bg-3); display: grid; place-items: center; font-size: 11px; color: var(--text-2); }
  .opts { min-height: 28px; font-size: 12.5px; }
  .embed { display: grid; gap: 8px; padding: 10px 12px; border-left: 4px solid; border-radius: 6px; background: var(--bg-2); }
  .grid2 { display: grid; grid-template-columns: 1fr 1fr; gap: 10px; }
  .color { padding: 2px; height: 34px; }
  .field { display: grid; gap: 4px; font-size: 12.5px; color: var(--text-2); }
  .add { flex-wrap: wrap; }
  .more { width: 120px; height: 28px; font-size: 13px; }
  small { font-size: 12px; }
</style>
