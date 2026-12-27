<script lang="ts">
  import { S } from '../state.svelte';
  import { choose, prepare, take } from '../video';
  import Icon from './Icon.svelte';
  import Picture from './Picture.svelte';
  /** `video`: moving pictures are allowed as well. */
  let { value, onset, video = false }: { value: string; onset: (v: string) => void; video?: boolean } = $props();
  const moves = $derived(video && value.endsWith('.film'));
  $effect(() => void (video && prepare()));
  const done = (v?: string) => v && onset(v);
  function type(i: HTMLInputElement) {
    S.cfg.settings.video_fps = Math.min(30, Math.max(1, Math.round(+i.value) || 15));
    i.value = S.cfg.settings.video_fps;
  }
  const pick = async () => done(await choose(video));
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="box" ondragover={(e) => e.preventDefault()}
  ondrop={async (e) => { e.preventDefault(); const f = e.dataTransfer?.files[0]; if (f) done(await take(f, video)); }}>
  <button class="shot" onclick={pick} aria-label={video ? 'Choose a picture or video' : 'Choose a picture'}>
    {#if value}<Picture name={value} panel />{:else}<span class="dim"><Icon name={video ? 'film' : 'image-up'} size={26} />Click or drop a picture{video ? ' or video' : ''}</span>{/if}
  </button>
  {#if value}<div class="row"><button class="small" onclick={pick}>Change</button><button class="small ghost" onclick={() => onset('')}>Remove</button></div>{/if}
  {#if moves}
    <label class="fps"><span class="row"><span class="grow">Pictures per second (FPS)</span>
      <input class="num" type="number" min="1" max="30" value={S.cfg.settings.video_fps} onchange={(e) => type(e.currentTarget)} /></span>
      <input type="range" min="1" max="30" aria-label="Pictures per second" bind:value={S.cfg.settings.video_fps} /></label>
    <label class="fps"><span>Darker behind keys: {S.cfg.settings.video_dim}%</span><input type="range" min="0" max="80" step="5" bind:value={S.cfg.settings.video_dim} /></label>
    <small class="dim">For all videos. {#if S.videoFps >= 0 && S.device}Your deck shows {S.videoFps} right now.{/if} If it can't keep up, it skips pictures. Videos over 2 minutes never get more FPS than when you added them.</small>
  {:else if video}<small class="dim">Videos and GIFs play without sound and start over at the end. Those over 2 minutes are kept with the FPS set at that moment (at least 15).</small>{/if}
</div>

<style>
  .box { display: flex; flex-direction: column; gap: 6px; width: 250px; }
  .shot { width: 250px; aspect-ratio: 5 / 3; padding: 0; overflow: hidden; background: var(--bg); border-style: dashed; }
  .shot span { display: flex; flex-direction: column; align-items: center; gap: 8px; }
  .fps { display: flex; flex-direction: column; gap: 4px; }
  .num { width: 64px; }
</style>
