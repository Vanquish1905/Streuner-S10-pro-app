<script lang="ts">
  import { call } from '../state.svelte';
  let { name, panel = false }: { name: string; panel?: boolean } = $props();
  let src = $state('');
  $effect(() => {
    const want = name;
    src = '';
    if (want) call<string>('picture', { name: want, panel }).then((s) => want === name && (src = s ?? ''));
  });
</script>

{#if src}<img {src} alt="" draggable="false" />{/if}

<style>
  img { max-width: 100%; max-height: 100%; object-fit: contain; display: block; }
</style>
