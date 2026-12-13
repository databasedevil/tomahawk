<script>
  // JavaScript editor (CodeMirror 6). `value` is read once on mount and when `key` changes.
  import { onMount, onDestroy } from "svelte";
  import { EditorView, basicSetup } from "codemirror";
  import { keymap } from "@codemirror/view";
  import { indentWithTab } from "@codemirror/commands";
  import { javascript } from "@codemirror/lang-javascript";
  import { oneDark } from "@codemirror/theme-one-dark";

  let { value = "", key = "", onchange, onsave } = $props();
  let host;
  let view;
  let loadedKey = null;

  function load() {
    view?.destroy();
    view = new EditorView({
      parent: host,
      doc: value,
      extensions: [
        basicSetup,
        javascript(),
        oneDark,
        keymap.of([indentWithTab, { key: "Mod-s", preventDefault: true, run: () => (onsave?.(), true) }]),
        EditorView.updateListener.of((u) => u.docChanged && onchange?.(u.state.doc.toString())),
        EditorView.theme({ "&": { height: "100%", fontSize: "13px" }, ".cm-scroller": { fontFamily: '"Cascadia Mono", Consolas, monospace' } }),
      ],
    });
    loadedKey = key;
  }
  onMount(load);
  $effect(() => {
    if (host && key !== loadedKey) load();
  });
  onDestroy(() => view?.destroy());
</script>

<div class="editor" bind:this={host}></div>

<style>
  .editor { height: 100%; min-height: 280px; border: 1px solid var(--line-strong); border-radius: 10px; overflow: hidden; }
  .editor :global(.cm-editor) { height: 100%; }
  .editor :global(.cm-editor.cm-focused) { outline: none; }
</style>
