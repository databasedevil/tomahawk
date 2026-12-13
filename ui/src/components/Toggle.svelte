<script>
  let { checked = false, onchange, disabled = false, label = "" } = $props();
</script>

<button class="toggle" class:on={checked} role="switch" aria-checked={checked} aria-label={label} {disabled}
  onclick={() => onchange?.(!checked)}>
  <span></span>
</button>

<style>
  .toggle { width: 36px; height: 20px; border-radius: 10px; border: 1px solid var(--line-strong); background: var(--bg-3);
    position: relative; padding: 0; cursor: pointer; transition: background .15s, border-color .15s; flex: none; }
  .toggle span { position: absolute; top: 2px; left: 2px; width: 14px; height: 14px; border-radius: 50%; background: var(--text-3); transition: transform .15s, background .15s; }
  .toggle.on { background: var(--accent); border-color: var(--accent); }
  .toggle.on span { transform: translateX(16px); background: #fff; }
  .toggle:disabled { opacity: .5; cursor: default; }
</style>
