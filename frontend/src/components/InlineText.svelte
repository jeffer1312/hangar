<script lang="ts">
  import { httpTextParts, questionParts } from '@hangar/core';
  let { text, plain = false }: { text: string; plain?: boolean } = $props();
  const parts = $derived(plain ? httpTextParts(text) : questionParts(text));
  function open(event: MouseEvent) {
    event.stopPropagation();
    if (window.getSelection()?.isCollapsed === false) event.preventDefault();
  }
</script>

{#each parts as part}{#if part.kind === 'link'}<a href={part.href ?? part.text} target="_blank" rel="noopener noreferrer" onclick={open} onkeydown={(event) => event.stopPropagation()}>{part.text}</a>{:else if part.kind === 'code'}<code>{part.text}</code>{:else}{part.text}{/if}{/each}

<style>
  a { color: var(--accent); text-decoration: underline; overflow-wrap: anywhere; }
  code { font-family: var(--font-mono); font-size: 0.85em; background: var(--surface-inset); padding: 2px 6px; border-radius: 4px; }
</style>
