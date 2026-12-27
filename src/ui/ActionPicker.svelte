<script lang="ts">
  import { focus, S } from '../state.svelte';
  import Icon from './Icon.svelte';
  let { onpick, onclose, steps = false, nested = false, none = false }:
    { onpick: (kind: string) => void; onclose: () => void; steps?: boolean; nested?: boolean; none?: boolean } = $props();
  let q = $state('');
  // Folder keys and live displays only make sense directly on a key.
  const ok = (k: any) => (steps || !k.step_only) && (!k.os || S.linux) && !(nested && /^(info\.|folder\.|flow\.(multi|toggle|random|cycle))/.test(k.kind));
  const cats = $derived(S.catalog
    .map((c) => ({ ...c, actions: c.actions.filter((a) => ok(a) && (c.name + ' ' + a.name).toLowerCase().includes(q.toLowerCase().trim())) }))
    .filter((c) => c.actions.length));
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && onclose()} />
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="back" onclick={(e) => e.target === e.currentTarget && onclose()}>
  <div class="modal" role="dialog" aria-label="Choose an action">
    <header><input placeholder="Search actions" bind:value={q} {@attach focus} />
      {#if none}<button onclick={() => onpick('')}>Nothing</button>{/if}
      <button class="icon ghost" aria-label="Close" onclick={onclose}><Icon name="x" /></button></header>
    <div class="scroll body">
      {#each cats as c (c.name)}
        <h3 class="row"><Icon name={c.icon} size={16} /> {c.name}</h3>
        <div class="grid">{#each c.actions as a (a.kind)}<button onclick={() => onpick(a.kind)}><Icon name={a.icon} size={17} /><span>{a.name}</span></button>{/each}</div>
      {:else}<p class="dim">Nothing matches "{q}".</p>{/each}
    </div>
  </div>
</div>

<style>
  .body { padding: 16px; display: flex; flex-direction: column; gap: 10px; }
  .grid { display: grid; grid-template-columns: repeat(3, 1fr); gap: 7px; margin-bottom: 10px; }
  .grid button { justify-content: flex-start; text-align: left; }
</style>
