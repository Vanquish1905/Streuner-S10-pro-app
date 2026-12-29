<script lang="ts">
  import { S, page, place, type Sel } from '../state.svelte';
  import { entries, isFav, put, symbol, type Entry } from '../sounds';
  import Icon from './Icon.svelte';
  let q = $state('');
  let open = $state<Record<string, boolean>>({ Open: true });
  const cats = $derived(S.catalog
    .map((c) => ({ ...c, actions: c.actions.filter((a) => !a.step_only && (!a.os || S.linux) && (c.name + ' ' + a.name + ' ' + (a.desc ?? '')).toLowerCase().includes(q.toLowerCase().trim())) }))
    .filter((c) => c.actions.length));

  // Favourites and own sounds are right here; a search finds the others too.
  const sounds = $derived(entries().filter((e) => (q.trim() ? e.name.toLowerCase().includes(q.toLowerCase().trim()) : isFav(e.file) || e.mine)).slice(0, 40));
  const free = (): Sel | null => { const i = page().keys.findIndex((k) => !k); return S.sel ?? (i >= 0 ? { type: 'key', i } : null); };
  const useSound = (e: Entry) => { const s = free(); if (s) put(e, s); };

  /** A click uses the selected control, or the first free key. */
  function use(kind: string) {
    const s = free();
    if (s) place(kind, s);
  }
</script>

{#snippet own()}
  {#each sounds as e (e.file)}
    <button class="act ghost" title="Sound: {e.name}" draggable="true" onclick={() => useSound(e)}
      ondragstart={(d) => { S.drag = { kind: 'sound.play', p: { path: e.file } }; d.dataTransfer!.setData('text/plain', ''); d.dataTransfer!.effectAllowed = 'copyMove'; }}
      ondragend={() => (S.drag = null)}><span class="chip"><Icon name={symbol(e)} size={16} /></span><span class="cut">{e.name}</span></button>
  {/each}
{/snippet}

<aside>
  <div class="top"><input type="search" placeholder="Search actions" bind:value={q} /></div>
  <div class="scroll list">
    {#each cats as c (c.name)}
      {@const shown = !!q || open[c.name]}
      <button class="cat ghost" aria-expanded={shown} onclick={() => (open[c.name] = !open[c.name])}>
        <Icon name={c.icon} size={17} /><span class="grow">{c.name}</span><Icon name={shown ? 'chevron-down' : 'chevron-right'} size={15} />
      </button>
      {#if shown}
        {#each c.actions as a (a.kind)}
          <button class="act ghost" title={a.desc} draggable="true" onclick={() => use(a.kind)}
            ondragstart={(e) => { S.drag = { kind: a.kind }; e.dataTransfer!.setData('text/plain', ''); e.dataTransfer!.effectAllowed = 'copyMove'; }}
            ondragend={() => (S.drag = null)}><span class="chip"><Icon name={a.icon} size={16} /></span>{a.name}</button>
        {/each}
      {/if}
      {#if shown && c.name === 'Soundboard'}{@render own()}
        <button class="act ghost" onclick={() => (S.board = true)}><span class="chip"><Icon name="plus" size={16} /></span>All sounds…</button>{/if}
    {:else}{#if sounds.length}{@render own()}{:else}<p class="dim pad">Nothing matches "{q}".</p>{/if}{/each}
    {#if q.trim() && cats.length && !cats.some((c) => c.name === 'Soundboard')}{@render own()}{/if}
  </div>
  <p class="dim small tip">Drag an action onto a key, or click it to fill the selected one.</p>
</aside>

<style>
  aside { background: var(--side); border-right: 1px solid var(--line); display: flex; flex-direction: column; width: 244px; flex: none; }
  .top { padding: 12px; }
  .list { flex: 1; padding: 0 8px; }
  .cat { width: 100%; text-align: left; font-weight: 600; padding: 8px; }
  .act { width: 100%; justify-content: flex-start; text-align: left; padding: 4px 8px 4px 14px; cursor: grab; }
  .chip { width: 28px; height: 28px; border-radius: 7px; background: var(--card); display: grid; place-items: center; flex: none; }
  .tip { padding: 10px 14px; border-top: 1px solid var(--line); }
  .cut { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .pad { padding: 10px; }
</style>
