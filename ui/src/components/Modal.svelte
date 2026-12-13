<script>
  let { title, onclose, children, footer, width = 480 } = $props();
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={(e) => e.target === e.currentTarget && onclose?.()}>
  <div class="modal" style="width:{width}px" role="dialog" aria-modal="true" aria-label={title}>
    <header><h3>{title}</h3><button class="icon-btn" onclick={onclose} aria-label="Close">✕</button></header>
    <div class="body">{@render children()}</div>
    {#if footer}<footer>{@render footer()}</footer>{/if}
  </div>
</div>

<style>
  .backdrop { position: fixed; inset: 0; background: rgba(5,6,9,.6); display: grid; place-items: center; z-index: 50; backdrop-filter: blur(2px); }
  .modal { background: var(--bg-2); border: 1px solid var(--line-strong); border-radius: 14px; box-shadow: 0 24px 60px rgba(0,0,0,.5); max-width: calc(100vw - 48px); }
  header { display: flex; align-items: center; justify-content: space-between; padding: 16px 20px 0; }
  h3 { margin: 0; font-size: 16px; }
  .body { padding: 16px 20px; display: grid; gap: 14px; }
  footer { padding: 14px 20px; border-top: 1px solid var(--line); display: flex; justify-content: flex-end; gap: 8px; }
</style>
