<script lang="ts">
  let { value, onchange }: { value: string; onchange: (v: string) => void } = $props();
  let recording = $state(false);
  let down = $state<string[]>([]);
  let label: Record<string, string> = {};
  const MODS: Record<string, string> = { Control: 'Ctrl', Shift: 'Shift', Alt: 'Alt', Meta: 'Super', OS: 'Super', AltGraph: 'AltGr' };
  const isMod = (code: string) => /^(Control|Shift|Alt|Meta|OS)/.test(code);
  const shown = $derived(value ? (value.split('|')[1] ?? value) : '');
  const SPECIAL = [
    ...Array.from({ length: 12 }, (_, i) => `F${i + 13}`), 'PrintScreen', 'Escape', 'MediaPlayPause', 'MediaTrackNext',
    'MediaTrackPrevious', 'AudioVolumeUp', 'AudioVolumeDown', 'AudioVolumeMute', 'MetaLeft', 'Pause', 'ScrollLock',
  ];

  function name(e: KeyboardEvent) {
    if (MODS[e.key]) return MODS[e.key];
    if (e.code.startsWith('Numpad')) return 'Num ' + (e.key.length === 1 ? e.key : e.code.slice(6));
    if (e.code === 'Space') return 'Space';
    // With Shift held, "1" reports "!". The key itself is what matters.
    if (/^(Key|Digit)/.test(e.code)) return /^[\p{L}\d]$/u.test(e.key) ? e.key.toUpperCase() : e.code.replace(/^(Key|Digit)/, '');
    return e.key.length === 1 ? e.key.toUpperCase() : e.key.replace('Arrow', '');
  }
  function finish(codes: string[]) {
    recording = false;
    if (codes.length) onchange(codes.join('+') + '|' + codes.map((c) => label[c] ?? c).join('+'));
    down = [];
  }
  function keydown(e: KeyboardEvent) {
    if (!recording) return;
    e.preventDefault();
    e.stopPropagation();
    if (!e.code || down.includes(e.code)) return;
    label[e.code] = name(e);
    down = [...down, e.code];
    if (!isMod(e.code)) finish(down);
  }
  function keyup(e: KeyboardEvent) {
    if (!recording) return;
    e.preventDefault();
    if (e.code === 'PrintScreen') { label[e.code] = 'Print'; finish([...down, e.code]); }
    else if (down.length) finish(down); // only modifiers, like a single Ctrl
  }
  function add(code: string) {
    const cur = value.split('|')[0];
    const mods = cur.split('+').filter(isMod);
    const labels = shown.split('+').slice(0, mods.length);
    onchange([...mods, code].join('+') + '|' + [...labels, code.replace(/^(Media|Audio)/, '')].join('+'));
  }
</script>

<svelte:window onkeydowncapture={keydown} onkeyupcapture={keyup} onblur={() => (recording = false)} />
<div class="row">
  <button class="grow box" class:recording onclick={(e) => { down = []; recording = !recording; e.currentTarget.blur(); }}>
    {#if recording}Press the keys now{:else if shown}
      {#each shown.split('+') as k}<kbd>{k}</kbd>{/each}
    {:else}<span class="dim">Click, then press keys</span>{/if}
  </button>
  {#if value}<button class="ghost small" onclick={() => onchange('')}>Clear</button>{/if}
</div>
<select class="small" value="" aria-label="Special keys" onchange={(e) => { if (e.currentTarget.value) add(e.currentTarget.value); e.currentTarget.value = ''; }}>
  <option value="">Keys my keyboard doesn't have…</option>
  {#each SPECIAL as s}<option value={s}>{s.replace(/([a-z])([A-Z])/g, '$1 $2')}</option>{/each}
</select>

<style>
  .box { min-height: 38px; background: var(--bg); flex-wrap: wrap; }
  .recording { border-color: var(--blue); color: var(--blue); }
  kbd { background: var(--card); border: 1px solid var(--line); border-bottom-width: 2px; border-radius: 6px; padding: 1px 8px; font: inherit; font-size: 13px; }
</style>
