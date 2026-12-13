<script>
  import { onMount, onDestroy } from "svelte";
  import { app } from "../lib/store.svelte.js";
  import { api } from "../lib/api.js";
  import Icon from "../components/Icon.svelte";

  let files = $state([]);
  let current = $state(null);
  let text = $state("");
  let follow = $state(true);
  let pre;
  let timer;

  async function load() {
    files = await api.logFiles().catch(() => []);
    if (!current && files.length) current = files.find((f) => f.startsWith("nginx-error")) ?? files[0];
    if (current) {
      text = await api.logTail(current, 400).catch((e) => String(e));
      if (follow && pre) requestAnimationFrame(() => (pre.scrollTop = pre.scrollHeight));
    }
  }
  onMount(() => {
    load();
    timer = setInterval(() => follow && load(), 2500);
  });
  onDestroy(() => clearInterval(timer));
</script>

<div class="page logs">
  <div class="page-head">
    <div><h1>Logs</h1><p>Service output from <span class="mono selectable">{app.overview?.root}\logs</span></p></div>
    <div class="spacer"></div>
    <label class="row faint follow"><input type="checkbox" bind:checked={follow} /> Follow</label>
    <button class="btn" onclick={load}><Icon name="refresh" size={15} /> Refresh</button>
    <button class="btn" onclick={() => api.openPath(`${app.overview?.root}\\logs`)}><Icon name="folder" size={15} /> Open folder</button>
  </div>
  <div class="body">
    <div class="files">
      {#each files as f}
        <button class:active={f === current} onclick={() => { current = f; load(); }}>{f}</button>
      {:else}
        <span class="faint">No logs yet. Start a service first.</span>
      {/each}
    </div>
    <pre class="card selectable" bind:this={pre}>{text || " "}</pre>
  </div>
</div>

<style>
  .logs { display: flex; flex-direction: column; }
  .follow { gap: 6px; font-size: 13px; }
  .body { flex: 1; min-height: 0; display: grid; grid-template-columns: 220px 1fr; gap: 12px; }
  .files { display: grid; align-content: start; gap: 2px; overflow: auto; }
  .files button { text-align: left; border: none; background: none; color: var(--text-2); padding: 7px 10px; border-radius: 7px; cursor: pointer; font-size: 13px;
    overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .files button:hover { background: var(--bg-2); }
  .files button.active { background: var(--bg-3); color: var(--text); }
  pre { margin: 0; padding: 14px 16px; overflow: auto; white-space: pre-wrap; word-break: break-all; color: var(--text-2); line-height: 1.55; }
</style>
