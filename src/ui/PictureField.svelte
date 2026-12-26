<script lang="ts">
  import { open } from '@tauri-apps/plugin-dialog';
  import { call, toBase64 } from '../state.svelte';
  import Icon from './Icon.svelte';
  import Picture from './Picture.svelte';
  let { value, onset }: { value: string; onset: (v: string) => void } = $props();
  async function pick() {
    const r = await open({ filters: [{ name: 'Pictures', extensions: ['png', 'jpg', 'jpeg', 'webp', 'gif', 'bmp', 'svg'] }] });
    if (r) done(await call('import_picture', { path: r }));
  }
  const done = (v?: string) => v && onset(v);
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="box" ondragover={(e) => e.preventDefault()}
  ondrop={async (e) => { e.preventDefault(); const f = e.dataTransfer?.files[0]; if (f) done(await call('import_picture', { data: await toBase64(f) })); }}>
  <button class="shot" onclick={pick} aria-label="Choose a picture">
    {#if value}<Picture name={value} panel />{:else}<span class="dim"><Icon name="image-up" size={26} />Click or drop a picture</span>{/if}
  </button>
  {#if value}<div class="row"><button class="small" onclick={pick}>Change</button><button class="small ghost" onclick={() => onset('')}>Remove</button></div>{/if}
</div>

<style>
  .box { display: flex; flex-direction: column; gap: 6px; width: 250px; }
  .shot { width: 250px; aspect-ratio: 5 / 3; padding: 0; overflow: hidden; background: var(--bg); border-style: dashed; }
  .shot span { display: flex; flex-direction: column; align-items: center; gap: 8px; }
</style>
