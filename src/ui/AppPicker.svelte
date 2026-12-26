<script lang="ts" module>
  export type App = { id: string; name: string; exe: string; suggested: boolean };
  let cache: Promise<App[]> | null = null;
  const pics = new Map<string, string | null>();
</script>

<script lang="ts">
  import { call, focus } from '../state.svelte';
  import Icon from './Icon.svelte';
  let { value, onpick }: { value: string; onpick: (a: App) => void } = $props();
  let apps = $state<App[]>([]);
  let loading = $state(true);
  // svelte-ignore state_referenced_locally
  let open = $state(!value);
  let q = $state('');
  let shots = $state<Record<string, string | null>>({});

  function load(fresh = false) {
    loading = true;
    if (fresh || !cache) cache = call<App[]>('list_apps').then((a) => a ?? []);
    cache.then((a) => { apps = a; loading = false; });
  }
  load();
  const cur = $derived(apps.find((a) => a.id === value));
  const hits = $derived.by(() => {
    const w = q.toLowerCase().trim().split(/\s+/);
    return apps.filter((a) => w.every((x) => (a.name + ' ' + a.exe).toLowerCase().includes(x)));
  });

  /** Loads an icon only once its row is visible. */
  function lazy(el: HTMLElement, id: string) {
    const o = new IntersectionObserver(async ([e]) => {
      if (!e.isIntersecting) return;
      o.disconnect();
      if (!pics.has(id)) pics.set(id, (await call<string | null>('app_icon', { id })) ?? null);
      shots[id] = pics.get(id)!;
    });
    o.observe(el);
    return { destroy: () => o.disconnect() };
  }
  function pick(a: App) { open = false; onpick(a); }
</script>

{#snippet item(a: App)}
  <button class="app ghost" class:cur={a.id === value} onclick={() => pick(a)} use:lazy={a.id}>
    <span class="pic">{#if shots[a.id]}<img src={shots[a.id]} alt="" />{:else}<Icon name="app-window" size={20} />{/if}</span>
    <span class="name">{a.name}</span>
  </button>
{/snippet}

<button class="now" onclick={() => (open = !open)}>
  <span class="grow">{cur?.name ?? (value ? 'App is no longer installed' : 'Choose an app')}</span><Icon name={open ? 'chevron-up' : 'chevron-down'} size={16} />
</button>
{#if open}
  <div class="list">
    <div class="row">
      <input placeholder="Search {apps.length} apps" bind:value={q} {@attach focus}
        onkeydown={(e) => { if (e.key === 'Enter' && hits[0]) pick(hits[0]); if (e.key === 'Escape') open = false; }} />
      <button class="icon" title="Search the PC again" aria-label="Search the PC again" onclick={() => load(true)}><Icon name="refresh-cw" size={15} /></button>
    </div>
    <div class="scroll">
      {#if loading}<p class="dim pad">Looking for apps…</p>
      {:else if !hits.length}<p class="dim pad">No app found. You can use "Open file" for programs that aren't installed.</p>
      {:else if q}{#each hits as a (a.id)}{@render item(a)}{/each}
      {:else}
        {#if hits.some((a) => a.suggested)}<p class="head">Suggested</p>{/if}
        {#each hits.filter((a) => a.suggested) as a (a.id)}{@render item(a)}{/each}
        <p class="head">All apps</p>
        {#each hits.filter((a) => !a.suggested) as a (a.id)}{@render item(a)}{/each}
      {/if}
    </div>
  </div>
{/if}

<style>
  .now { width: 100%; text-align: left; background: var(--bg); }
  .now .grow { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .list { border: 1px solid var(--line); border-radius: 10px; padding: 8px; background: var(--bg); display: flex; flex-direction: column; gap: 6px; }
  .scroll { max-height: 280px; }
  .app { width: 100%; justify-content: flex-start; padding: 5px 6px; }
  .cur { background: var(--hover); }
  .pic { width: 26px; height: 26px; display: grid; place-items: center; flex: none; color: var(--dim); }
  .pic img { width: 26px; height: 26px; object-fit: contain; }
  .name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .head { font-size: 12.5px; color: var(--dim); padding: 8px 6px 3px; }
  .pad { padding: 10px 6px; }
</style>
