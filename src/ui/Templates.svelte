<script lang="ts">
  import { S, addTemplate } from '../state.svelte';
  import Icon from './Icon.svelte';
  const close = () => (S.templates = false);
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && close()} />
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="back" onclick={(e) => e.target === e.currentTarget && close()}>
  <div class="modal" role="dialog" aria-label="Ready-made profiles">
    <header><h2 class="grow">Ready-made profiles</h2><button class="icon ghost" aria-label="Close" onclick={close}><Icon name="x" /></button></header>
    <div class="scroll body">
      <p class="dim">Adds a new profile that you can change as you like. Your other profiles stay as they are.</p>
      <div class="grid">
        {#each S.presets.profiles as p (p.name)}
          <button onclick={() => { addTemplate(p); close(); }}><Icon name={p.icon} size={26} /><span><b>{p.name}</b><small class="dim">{p.desc}</small></span></button>
        {/each}
      </div>
    </div>
  </div>
</div>

<style>
  .body { padding: 16px; display: flex; flex-direction: column; gap: 14px; }
  .grid { display: grid; grid-template-columns: 1fr 1fr; gap: 10px; }
  .grid button { justify-content: flex-start; text-align: left; align-items: flex-start; gap: 13px; padding: 14px; }
  small { display: block; margin-top: 3px; font-weight: 400; }
</style>
