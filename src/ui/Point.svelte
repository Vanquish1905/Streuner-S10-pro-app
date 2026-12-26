<script lang="ts">
  import { call } from '../state.svelte';
  import Icon from './Icon.svelte';
  let { x, y, onset }: { x: number; y: number; onset: (x: number, y: number) => void } = $props();
  let left = $state(0);
  async function pick() {
    for (left = 3; left > 0; left--) await new Promise((r) => setTimeout(r, 1000));
    const p = await call<[number, number]>('mouse_position');
    if (p) onset(p[0], p[1]);
  }
</script>

<div class="row">
  <span class="dim">X</span><input type="number" aria-label="X" value={x} oninput={(e) => onset(+e.currentTarget.value, y)} />
  <span class="dim">Y</span><input type="number" aria-label="Y" value={y} oninput={(e) => onset(x, +e.currentTarget.value)} />
</div>
<button onclick={pick} disabled={left > 0}><Icon name="locate" size={15} /> {left ? `Put the mouse there … ${left}` : 'Use the mouse position'}</button>
