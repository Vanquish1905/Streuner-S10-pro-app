<script lang="ts">
  import { page } from '../state.svelte';
  import { choose, prepare } from '../video';
  import Icon from './Icon.svelte';
  import Picture from './Picture.svelte';
  import PictureField from './PictureField.svelte';
  let chosen = $state(0);
  const all = $derived([page().wallpaper, ...page().wallpapers].filter(Boolean));
  const at = $derived(Math.min(chosen, Math.max(0, all.length - 1)));
  $effect(() => void prepare());
  function keep(v: string[]) {
    page().wallpaper = v[0] ?? '';
    page().wallpapers = v.slice(1);
  }
  const put = (v: string) => keep(all.length ? all.map((x, i) => (i === at ? v : x)).filter(Boolean) : [v]);
  async function add() {
    const p = page().id;
    const v = await choose(true);
    if (!v || page().id !== p) return;
    keep([...all, v]);
    chosen = all.length - 1;
  }
</script>

{#if all.length}
  <div class="all">
    {#if all.length > 1}{#each all as name, i}<button class="one" class:on={i === at} aria-label="Background {i + 1}" aria-pressed={i === at} onclick={() => (chosen = i)}><Picture {name} panel /></button>{/each}{/if}
    <button class="small" onclick={add}><Icon name="plus" size={14} /> Add another</button>
  </div>
  {#if all.length > 1}<small class="dim">Switch between them on the deck with a knob or key: "Next background".</small>{/if}
{/if}
<PictureField video value={all[at] ?? ''} onset={put} />

<style>
  .all { display: flex; flex-wrap: wrap; gap: 6px; width: 250px; margin-bottom: 6px; }
  .one { width: 58px; aspect-ratio: 5 / 3; padding: 0; overflow: hidden; }
  .one.on { outline: 2px solid var(--blue); outline-offset: 1px; }
  small { width: 250px; }
</style>
