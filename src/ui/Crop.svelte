<script lang="ts">
  import { onDestroy } from 'svelte';
  import { S, call } from '../state.svelte';
  import { cutView, isLink } from '../video';
  import Icon from './Icon.svelte';

  const [W, H, MIN, MAX] = [800, 480, 0.1, 10];
  /** Where the keys and the strip are on the panel, like `tile_origin` in protocol.rs. */
  const KEYS = Array.from({ length: 14 }, (_, i) => (i < 10 ? [7 + 169 * (i % 5), 5 + 174 * Math.floor(i / 5), 112] : [6 + 204 * (i - 10), 353, 176]));
  const { value, onset } = S.crop!;
  const [view, name] = cutView(value);
  const video = isLink(name) || name.endsWith('.film');
  const first = view.slice(5, -1).split(',').map(Number);
  const known = first.length === 3 && first.every(Number.isFinite);
  let [x, y, zoom] = $state(known ? first : [0.5, 0.5, 1]);
  let img = $state<{ src: string; w: number; h: number } | null>(null);
  let failed = $state(false);
  let keys = $state(true);
  let wide = $state(0); // how many screen pixels the panel is wide

  const cover = $derived(img ? Math.max(W / img.w, H / img.h) : 1);
  const whole = $derived(img ? Math.min(W / img.w, H / img.h) / cover : 1);
  const box = $derived.by(() => {
    const [w, h] = img ? [img.w * cover * zoom, img.h * cover * zoom] : [0, 0];
    return { w, h, left: W / 2 - x * w, top: H / 2 - y * h };
  });

  // Videos go on playing in here, just with fewer pictures.
  let gone = false;
  onDestroy(() => (gone = true));
  const begin = performance.now();
  async function load(at?: number) {
    const r = await call<[string, number, number] | null>('whole_picture', { name, at });
    if (gone) return;
    if (r) img = { src: r[0], w: r[1], h: r[2] };
    else if (at === undefined) return void (failed = true);
    if (video) setTimeout(() => !gone && load(Math.round(performance.now() - begin)), 200);
  }
  load();

  const clamp = (v: number, a: number, b: number) => Math.min(b, Math.max(a, v));
  let timer: ReturnType<typeof setTimeout> | undefined;
  let dirty = false;
  function save() {
    clearTimeout(timer);
    if (!dirty) return;
    dirty = false;
    const same = x === 0.5 && y === 0.5 && zoom === 1;
    onset(same ? name : `view:${[x, y, zoom].map((n) => +n.toFixed(5)).join()}|${name}`);
  }
  function to(nx: number, ny: number, nz = zoom, now = false) {
    [x, y, zoom] = [clamp(nx, 0, 1), clamp(ny, 0, 1), clamp(nz, MIN, MAX)];
    dirty = true;
    clearTimeout(timer);
    if (now) save();
    else timer = setTimeout(save, 200);
  }
  /** Moves by panel pixels. */
  const move = (dx: number, dy: number) => to(x - dx / box.w, y - dy / box.h);
  /** Zooms, and what is at this place of the panel stays there. */
  function zoomTo(z: number, px = W / 2, py = H / 2) {
    if (!img) return;
    z = clamp(z, MIN, MAX);
    const k = z / zoom;
    to((W / 2 - px + (px - box.left) * k) / (box.w * k), (H / 2 - py + (py - box.top) * k) / (box.h * k), z);
  }
  function close() {
    save();
    S.crop = null;
  }
  onDestroy(save);

  let grab: null | { x: number; y: number; from: [number, number] } = null;
  let panel = $state<HTMLElement>();
  /** Lines up with the edges and the middle when it is close, given the size of the picture and the panel. */
  const snap = (v: number, size: number, all: number) => [0.5, all / 2 / size, 1 - all / 2 / size].find((s) => Math.abs(s - v) * size < 7) ?? v;
  function drag(e: PointerEvent) {
    if (!grab || !img) return;
    const k = W / wide;
    to(snap(grab.from[0] - ((e.clientX - grab.x) * k) / box.w, box.w, W), snap(grab.from[1] - ((e.clientY - grab.y) * k) / box.h, box.h, H));
  }
  function wheel(e: WheelEvent) {
    e.preventDefault();
    const r = panel!.getBoundingClientRect();
    const k = W / r.width;
    zoomTo(zoom * Math.exp(-clamp(e.deltaY, -100, 100) * 0.0015), (e.clientX - r.left) * k, (e.clientY - r.top) * k);
  }
  function key(e: KeyboardEvent) {
    e.stopPropagation(); // the window behind this one also listens
    if (e.key === 'Escape') return close();
    if ((e.target as HTMLElement).matches('input') || !img) return;
    const n = e.shiftKey ? 10 : 1;
    const by = ({ ArrowLeft: [-n, 0], ArrowRight: [n, 0], ArrowUp: [0, -n], ArrowDown: [0, n] } as Record<string, number[]>)[e.key];
    if (by) move(by[0], by[1]);
    else if (e.key === '+' || e.key === '=') zoomTo(zoom * 1.02);
    else if (e.key === '-') zoomTo(zoom / 1.02);
    else return;
    e.preventDefault();
  }
</script>

<svelte:window onkeydowncapture={key} />
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="back" onpointerdown={(e) => e.target === e.currentTarget && close()}>
  <div class="modal" role="dialog" aria-label="Move and zoom">
    <header>
      <h2 class="grow">Move and zoom</h2>
      <label class="row"><input type="checkbox" bind:checked={keys} /> Show keys</label>
      <button class="main" onclick={close}>Done</button>
    </header>
    <div class="area" class:ready={!!img} onpointerdown={(e) => { if (e.button) return; e.currentTarget.setPointerCapture(e.pointerId); grab = { x: e.clientX, y: e.clientY, from: [x, y] }; }}
      onpointermove={drag} onpointerup={() => { grab = null; save(); }} onpointercancel={() => (grab = null)} onwheel={(e) => { wheel(e); if (grab) grab = { x: e.clientX, y: e.clientY, from: [x, y] }; }}>
      <div class="panel" bind:this={panel} bind:clientWidth={wide}>
        {#if img}
          {@const k = wide / W}
          <img src={img.src} alt="" draggable="false" style:width="{box.w * k}px" style:height="{box.h * k}px" style:left="{box.left * k}px" style:top="{box.top * k}px" />
        {:else}<span class="dim wait">{failed ? 'This can\'t be shown right now.' : video ? 'Loading the video…' : 'Loading…'}</span>{/if}
        <div class="shade"></div>
        {#if keys}{#each KEYS as [l, t, w]}<i style:left="{l / 8}%" style:top="{t / 4.8}%" style:width="{w / 8}%" style:height="{112 / 4.8}%"></i>{/each}{/if}
      </div>
    </div>
    <footer>
      <div class="row">
        <button class="icon" aria-label="Zoom out" disabled={!img} onclick={() => zoomTo(zoom / 1.1)}><Icon name="zoom-out" size={16} /></button>
        <input class="grow" type="range" aria-label="Zoom" min={Math.log(MIN)} max={Math.log(MAX)} step="0.005" disabled={!img} value={Math.log(zoom)} oninput={(e) => zoomTo(Math.exp(+e.currentTarget.value))} />
        <button class="icon" aria-label="Zoom in" disabled={!img} onclick={() => zoomTo(zoom * 1.1)}><Icon name="zoom-in" size={16} /></button>
        <span class="num">{Math.round(zoom * 100)}%</span>
      </div>
      <div class="row">
        <button class="small" disabled={!img} onclick={() => to(0.5, 0.5, 1, true)}>Fill the deck</button>
        <button class="small" disabled={!img} onclick={() => to(0.5, 0.5, whole, true)}>Show all of it</button>
        <button class="small" disabled={!img} onclick={() => to(0.5, 0.5, zoom, true)}>Center</button>
        <span class="grow dim small">Drag to move, scroll to zoom. The arrow keys move it exactly, even past the edges, with Shift in bigger steps.</span>
      </div>
    </footer>
  </div>
</div>

<style>
  .modal { width: min(900px, 94vw); height: auto; max-height: 94vh; }
  h2 { margin: 0; }
  .area { position: relative; overflow: hidden; background: #000; display: grid; place-items: center; padding: 48px; touch-action: none; user-select: none; }
  .area.ready { cursor: grab; }
  .area.ready:active { cursor: grabbing; }
  .panel { position: relative; width: min(100%, calc((94vh - 290px) * 5 / 3)); aspect-ratio: 5 / 3; }
  .panel > * { position: absolute; pointer-events: none; }
  img { max-width: none; }
  .shade { inset: 0; box-shadow: 0 0 0 2000px rgb(0 0 0 / 0.68); outline: 2px solid var(--blue); }
  i { border: 1px solid rgb(255 255 255 / 0.85); border-radius: 8px; box-shadow: 0 0 0 1px rgb(0 0 0 / 0.6), inset 0 0 0 1px rgb(0 0 0 / 0.6); }
  .wait { inset: 0; display: grid; place-items: center; }
  footer { padding: 14px 16px; display: flex; flex-direction: column; gap: 12px; }
  .num { width: 52px; text-align: right; font-variant-numeric: tabular-nums; }
</style>
