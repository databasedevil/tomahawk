<script>
  let { values = [], width = 96, height = 26, max = null } = $props();
  const top = $derived(Math.max(max ?? 0, ...values, 1));
  const pts = $derived(
    values.map((v, i) => `${(i / Math.max(values.length - 1, 1)) * width},${height - 2 - (v / top) * (height - 4)}`).join(" ")
  );
</script>

<svg {width} {height} viewBox="0 0 {width} {height}" class="spark" aria-hidden="true">
  {#if values.length > 1}
    <polyline points="0,{height} {pts} {width},{height}" class="fill" />
    <polyline points={pts} class="line" />
  {/if}
</svg>

<style>
  .spark { display: block; }
  .line { fill: none; stroke: var(--accent); stroke-width: 1.5; vector-effect: non-scaling-stroke; }
  .fill { fill: color-mix(in srgb, var(--accent) 14%, transparent); stroke: none; }
</style>
