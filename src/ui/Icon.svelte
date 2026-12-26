<script lang="ts">
  import { icons } from '../state.svelte';
  let { name, size = 18 }: { name: string; size?: number } = $props();
  const id = $derived(name.includes(':') ? name : `lucide:${name}`);
  const body = $derived(icons.all[id]?.[0] ?? '');
</script>

<!-- The markup comes from the icon file bundled with the app, never from users. -->
{#if id.startsWith('brand:')}
  <svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true">{@html body.replace('#ffffff', 'currentColor')}</svg>
{:else}
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"
    stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">{@html body}</svg>
{/if}

<style>
  svg { flex: none; display: block; }
</style>
