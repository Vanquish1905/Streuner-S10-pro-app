<script lang="ts">
  import Hotkey from './Hotkey.svelte';
  import Icon from './Icon.svelte';
  import Point from './Point.svelte';
  type Step = { t: string; k?: string; ms?: number; x?: number; y?: number };
  let { value, onset }: { value: Step[]; onset: (v: Step[]) => void } = $props();
  let recording = $state(false);
  let timing = $state(true);
  let open = $state(-1);
  let got = $state<Step[]>([]);
  let last = 0;

  const TYPES: [string, string, string, Step][] = [
    ['tap', 'Press keys', 'keyboard', { t: 'tap', k: '' }], ['wait', 'Pause', 'hourglass', { t: 'wait', ms: 100 }],
    ['text', 'Type text', 'type', { t: 'text', k: '' }], ['click', 'Click', 'mouse-pointer-click', { t: 'click', k: 'left' }],
    ['move', 'Mouse to a point', 'move', { t: 'move', x: 0, y: 0 }], ['by', 'Move mouse by', 'move-horizontal', { t: 'by', x: 0, y: 0 }],
    ['scroll', 'Scroll', 'mouse', { t: 'scroll', y: -3 }], ['down', 'Hold keys down', 'arrow-down-to-line', { t: 'down', k: '' }],
    ['up', 'Let keys go', 'arrow-up-from-line', { t: 'up', k: '' }], ['mdown', 'Hold mouse button', 'mouse', { t: 'mdown', k: 'left' }],
    ['mup', 'Let mouse button go', 'mouse', { t: 'mup', k: 'left' }],
  ];
  const type = (s: Step) => TYPES.find((t) => t[0] === s.t);
  const about = (s: Step) =>
    s.t === 'wait' ? `${s.ms} ms` : s.t === 'move' ? `${s.x}, ${s.y}` : s.t === 'by' ? `${s.x}, ${s.y}` : s.t === 'scroll' ? String(s.y) : (s.k ?? '').split('|').pop() || '…';
  const edit = (i: number, p: Partial<Step>) => onset(value.map((s, n) => (n === i ? { ...s, ...p } : s)));
  function move(i: number, to: number) {
    const l = [...value];
    l.splice(to, 0, ...l.splice(i, 1));
    onset(l);
    open = open === i ? to : -1;
  }

  function add(s: Step) {
    const now = performance.now();
    if (timing && got.length && now - last > 15) got.push({ t: 'wait', ms: Math.round(now - last) });
    last = now;
    got.push(s);
  }
  function key(e: KeyboardEvent, down: boolean) {
    if (!recording) return;
    e.preventDefault();
    e.stopPropagation();
    if (!e.code || e.repeat) return;
    const name = e.code === 'Space' ? 'Space' : e.key.length === 1 && e.key.trim() ? e.key.toUpperCase() : e.code.replace(/^(Key|Digit)/, '').replace(/^(Shift|Control|Alt|Meta)(Left|Right)$/, '$1');
    // A key that was already down when the recording began has no beginning.
    if (down || got.some((s) => s.t === 'down' && s.k!.startsWith(e.code + '|'))) add({ t: down ? 'down' : 'up', k: `${e.code}|${name}` });
  }
  function start() {
    got = [];
    recording = true;
    (document.activeElement as HTMLElement)?.blur();
  }
  function stop() {
    recording = false;
    if (got.length) onset([...value, ...$state.snapshot(got)]);
  }
</script>

<svelte:window onkeydowncapture={(e) => key(e, true)} onkeyupcapture={(e) => key(e, false)} />
{#if recording}
  <div class="rec"><span class="grow">Press your keys now. {got.filter((s) => s.t !== 'wait').length} recorded</span><button class="main" onclick={stop}><Icon name="square" size={14} /> Stop</button></div>
{:else}
  <div class="row"><button class="grow" onclick={start}><Icon name="circle" size={14} /> Record keys</button>
    <label class="row small"><input type="checkbox" bind:checked={timing} /> with timing</label></div>
{/if}
{#if value.length}
  <ol class="scroll">
    {#each value as s, i}
      <li>
        <div class="row">
          <button class="ghost grow line" onclick={() => (open = open === i ? -1 : i)}><Icon name={type(s)?.[2] ?? 'circle'} size={14} /><span>{type(s)?.[1]}</span><b class="grow">{about(s)}</b></button>
          <button class="icon ghost" title="Move up" aria-label="Move up" disabled={!i} onclick={() => move(i, i - 1)}><Icon name="arrow-up" size={13} /></button>
          <button class="icon ghost" title="Remove" aria-label="Remove" onclick={() => { onset(value.filter((_, n) => n !== i)); open = -1; }}><Icon name="x" size={13} /></button>
        </div>
        {#if open === i}
          <div class="edit">
            {#if ['tap', 'down', 'up'].includes(s.t)}<Hotkey value={s.k ?? ''} onchange={(k) => edit(i, { k })} />
            {:else if s.t === 'wait'}<input type="number" min="0" aria-label="Milliseconds" value={s.ms} oninput={(e) => edit(i, { ms: Math.max(0, Math.round(+e.currentTarget.value)) })} />
            {:else if s.t === 'text'}<textarea aria-label="Text" value={s.k} oninput={(e) => edit(i, { k: e.currentTarget.value })}></textarea>
            {:else if s.t === 'move'}<Point x={s.x ?? 0} y={s.y ?? 0} onset={(x, y) => edit(i, { x: Math.round(x), y: Math.round(y) })} />
            {:else if s.t === 'by'}<div class="row"><span class="dim">X</span><input type="number" aria-label="X" value={s.x} oninput={(e) => edit(i, { x: Math.round(+e.currentTarget.value) })} /><span class="dim">Y</span><input type="number" aria-label="Y" value={s.y} oninput={(e) => edit(i, { y: Math.round(+e.currentTarget.value) })} /></div>
            {:else if s.t === 'scroll'}<input type="number" aria-label="Steps, negative is down" value={s.y} oninput={(e) => edit(i, { y: Math.round(+e.currentTarget.value) })} /><small class="dim">Negative numbers scroll down.</small>
            {:else}<select aria-label="Mouse button" value={s.k} onchange={(e) => edit(i, { k: e.currentTarget.value })}>{#each [['left', 'Left'], ['right', 'Right'], ['middle', 'Middle'], ['back', 'Back'], ['forward', 'Forward'], ...(s.t === 'click' ? [['double', 'Double click']] : [])] as [v, l]}<option value={v}>{l}</option>{/each}</select>{/if}
          </div>
        {/if}
      </li>
    {/each}
  </ol>
{/if}
<div class="row">
  <select class="grow" aria-label="Add a step" value="" onchange={(e) => { const t = TYPES.find((x) => x[0] === e.currentTarget.value); if (t) { onset([...value, { ...t[3] }]); open = value.length; } e.currentTarget.value = ''; }}>
    <option value="">Add a step…</option>{#each TYPES as [v, l]}<option value={v}>{l}</option>{/each}</select>
  {#if value.length}<button class="ghost small" onclick={() => onset([])}>Clear all</button>{/if}
</div>

<style>
  .rec { display: flex; align-items: center; gap: 10px; border: 1px solid var(--red); border-radius: 10px; padding: 8px 10px; }
  ol { list-style: none; margin: 0; padding: 4px; background: var(--bg); border-radius: 10px; max-height: 300px; }
  .line { justify-content: flex-start; text-align: left; padding: 4px 6px; gap: 7px; font-size: 13px; min-width: 0; }
  .line b { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .edit { padding: 6px; display: flex; flex-direction: column; gap: 6px; }
  .edit input, .edit select, .edit textarea { background-color: var(--card); }
</style>
