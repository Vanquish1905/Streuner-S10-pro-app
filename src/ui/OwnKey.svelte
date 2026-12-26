<script lang="ts">
  import { S, call, kinds, ownKeys, ownUses, profile, toast } from '../state.svelte';
  import Icon from './Icon.svelte';
  let { value, name, onset }: { value: string; name: string; onset: (v: string) => void } = $props();
  let busy = $state(false);
  let done = $state(false);
  const uses = $derived(ownUses());
  const label = (k: string, i: number) => {
    const by = k === value ? name || undefined : uses.get(k);
    const discord = kinds().some((x) => x.key?.startsWith(k + '|'));
    return `Key ${i + 1} (${k.replace('Own', 'extra ')})${by === undefined ? (discord ? ' · Discord' : '') : ` · ${by || 'in use'}`}`;
  };
  async function minecraft() {
    busy = true;
    S.cfg.settings.mc_profile = profile().id;
    await new Promise((r) => setTimeout(r, 500)); // until the last changes are saved
    const n = await call<number>('minecraft_names');
    busy = false;
    done = !!n;
    if (n) toast('Minecraft now knows the names', true);
  }
</script>

<select value={value} onchange={(e) => onset(e.currentTarget.value)}>
  {#if !value}<option value="">Choose…</option>{/if}
  {#each ownKeys() as k, i}<option value={k}>{label(k, i)}</option>{/each}
</select>
{#if value.startsWith('Own')}<small class="dim">Minecraft accepts this key, but some other games only know keys 1 to {ownKeys().findIndex((k) => k.startsWith('Own'))}.</small>{/if}
<button disabled={busy} onclick={minecraft}><Icon name="pickaxe" size={15} /> Show my names in Minecraft</button>
{#if done || S.cfg.settings.mc_profile === profile().id}
  <small class="dim">In Minecraft, open Options &gt; Resource Packs and turn on <b>S10 Studio</b> once. Your keys then have their names in the controls. After renaming a key, press F3 + T in the game.</small>
{/if}

<style>small { font-size: 12.5px; }</style>
