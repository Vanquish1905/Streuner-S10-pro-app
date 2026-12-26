<script lang="ts">
  import { open } from '@tauri-apps/plugin-dialog';
  import { call, focus, icons, toBase64 } from '../state.svelte';
  import AppPicker from './AppPicker.svelte';
  import Icon from './Icon.svelte';
  let { onpick, onclose }: { onpick: (icon: string) => void; onclose: () => void } = $props();
  let tab = $state('Symbols');
  let q = $state('');
  let url = $state('');
  let busy = $state(false);
  let limit = $state(240);

  const hits = $derived.by(() => {
    const pre = tab === 'Logos' ? 'brand:' : 'lucide:';
    const w = q.toLowerCase().trim().split(/\s+/);
    return Object.entries(icons.all).filter(([n, v]) => n.startsWith(pre) && w.every((x) => (n + ' ' + v[1]).toLowerCase().includes(x))).map(([n]) => n);
  });
  async function use(p: Promise<string | undefined>) {
    busy = true;
    const r = await p;
    busy = false;
    if (r) onpick(r);
  }
  async function file() {
    const r = await open({ filters: [{ name: 'Pictures', extensions: ['png', 'jpg', 'jpeg', 'webp', 'gif', 'bmp', 'ico', 'svg'] }] });
    if (r) use(call('import_picture', { path: r }));
  }
  async function data(f?: Blob | null) {
    if (f) use(call('import_picture', { data: await toBase64(f) }));
  }
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && onclose()}
  onpaste={(e) => { const f = [...(e.clipboardData?.files ?? [])][0]; if (f) { e.preventDefault(); data(f); } }} />
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="back" onclick={(e) => e.target === e.currentTarget && onclose()}
  ondragover={(e) => e.preventDefault()} ondrop={(e) => { e.preventDefault(); data(e.dataTransfer?.files[0]); }}>
  <div class="modal" role="dialog" aria-label="Choose an icon">
    <header>
      {#each ['Symbols', 'Logos', 'From an app', 'From a website'] as t}<button class:main={tab === t} onclick={() => { tab = t; limit = 240; }}>{t}</button>{/each}
      <span class="grow"></span>
      <button onclick={file}><Icon name="image-up" size={16} /> Own picture</button>
      <button class="icon ghost" aria-label="Close" onclick={onclose}><Icon name="x" /></button>
    </header>
    <div class="body scroll" onscroll={(e) => { const t = e.currentTarget; if (t.scrollTop + t.clientHeight > t.scrollHeight - 300) limit += 240; }}>
      {#if tab === 'From an app'}
        <AppPicker value="" onpick={(a) => use(call('use_app_icon', { id: a.id }))} />
      {:else if tab === 'From a website'}
        <form class="row" onsubmit={(e) => { e.preventDefault(); use(call('use_favicon', { url })); }}>
          <input placeholder="youtube.com" bind:value={url} /><button class="main" disabled={busy || !url}>{busy ? 'Loading…' : 'Get logo'}</button>
        </form>
      {:else}
        <input placeholder="Search {hits.length} {tab.toLowerCase()}" bind:value={q} {@attach focus} />
        <div class="grid">{#each hits.slice(0, limit) as n (n)}<button class="ghost" title={n.split(':')[1].replaceAll('-', ' ')} onclick={() => onpick(n)}><Icon name={n} size={26} /></button>{/each}</div>
      {/if}
      <p class="dim small">You can also drop a picture here or paste one with Ctrl+V.</p>
    </div>
  </div>
</div>

<style>
  .body { padding: 16px; display: flex; flex-direction: column; gap: 14px; flex: 1; }
  .body > * { flex: none; }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(52px, 1fr)); gap: 4px; }
  .grid button { height: 52px; padding: 0; }
</style>
