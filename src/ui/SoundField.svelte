<script lang="ts">
  import { S } from '../state.svelte';
  import { MINE, entries, groups, isFav, playing, tryOut } from '../sounds';
  import Icon from './Icon.svelte';
  let { value, onset }: { value: string; onset: (v: string) => void } = $props();
  const all = $derived(entries());
  const favs = $derived(all.filter((e) => isFav(e.file)));
  const file = $derived(value && !all.some((e) => e.file === value));
</script>

<div class="row">
  <select value={value} aria-label="Sound" onchange={(e) => onset(e.currentTarget.value)}>
    <option value="">Choose…</option>
    {#if file}<option value={value}>{value.startsWith('file:') ? 'Deleted from the soundboard' : value.split(/[\\/]/).pop()}</option>{/if}
    {#if favs.length}<optgroup label="Favourites">{#each favs as e}<option value={e.file}>{e.name}</option>{/each}</optgroup>{/if}
    {#each [MINE, ...groups()] as g}
      {@const l = all.filter((e) => e.group === g && !isFav(e.file))}
      {#if l.length}<optgroup label={g}>{#each l as e}<option value={e.file}>{e.name}</option>{/each}</optgroup>{/if}
    {/each}
  </select>
  <button class="icon" title="Try it" aria-label="Try it" disabled={!value} onclick={() => tryOut(value)}><Icon name={playing(value) ? 'square' : 'play'} size={15} /></button>
</div>
<button onclick={() => (S.board = true)}><Icon name="megaphone" size={15} /> Add and manage sounds</button>
