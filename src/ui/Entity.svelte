<script module lang="ts">
  type E = { id: string; name: string; state: string };
  /** Kept while the window is open, so choosing a second device is instant. */
  let known: E[] | undefined;
</script>
<script lang="ts">
  import { S, call, focus } from '../state.svelte';
  import Icon from './Icon.svelte';
  let { value, domains, onpick }: { value: string; domains: string; onpick: (id: string, name: string) => void } = $props();
  let all = $state.raw<E[]>(known ?? []);
  let open = $state(false);
  let busy = $state(false);
  let q = $state('');
  const kinds = $derived(domains.split(' ').filter(Boolean));
  const list = $derived(all.filter((e) => (!kinds.length || kinds.includes(e.id.split('.')[0])) && (e.name + ' ' + e.id).toLowerCase().includes(q.toLowerCase().trim())).slice(0, 80));
  async function show(again = false) {
    open = again || !open;
    if (!open || (known && !again)) return;
    if (!S.cfg.settings.ha_url || !S.secrets.ha_token) return void (S.settings = 'ha');
    busy = true;
    const r = await call<E[]>('ha_entities');
    if (r) all = known = r;
    busy = false;
  }
</script>

<button class="pick" onclick={() => show()}><Icon name="brand:homeassistant" size={16} /><span class="grow">{all.find((e) => e.id === value)?.name ?? (value || 'Choose…')}</span><Icon name="chevron-down" size={15} /></button>
{#if open}
  <div class="box">
    <div class="row"><input placeholder="Search devices" bind:value={q} {@attach focus} /><button class="icon ghost" title="Load again" aria-label="Load again" onclick={() => show(true)}><Icon name="refresh-cw" size={15} /></button></div>
    <div class="scroll list">
      {#each list as e (e.id)}<button class="ghost" onclick={() => { onpick(e.id, e.name); open = false; }}><span class="grow">{e.name}<small class="dim">{e.id}</small></span><span class="dim small">{e.state.slice(0, 14)}</span></button>
      {:else}<p class="dim small">{busy ? 'Loading…' : 'Nothing found. You can also type the ID below.'}</p>{/each}
    </div>
    <input aria-label="Device ID" placeholder="light.kitchen" value={value} onchange={(e) => onpick(e.currentTarget.value.trim(), '')} />
  </div>
{/if}

<style>
  .pick { justify-content: flex-start; text-align: left; }
  .box { background: var(--bg); border-radius: 10px; padding: 8px; display: flex; flex-direction: column; gap: 8px; }
  .box input { background-color: var(--card); }
  .list { max-height: 220px; display: flex; flex-direction: column; }
  .list button { justify-content: flex-start; text-align: left; padding: 5px 7px; flex: none; }
  small { display: block; font-size: 11.5px; }
</style>
