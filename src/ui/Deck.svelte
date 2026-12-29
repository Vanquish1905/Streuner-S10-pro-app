<script lang="ts">
  import { S, call, kindOf, move, page, place, tileAt, toBase64, setTile, newTile, type Sel } from '../state.svelte';
  import Icon from './Icon.svelte';
  let over = $state('');

  const id = (s: Sel) => s.type + s.i;
  const isSel = (s: Sel) => S.sel?.type === s.type && S.sel.i === s.i;
  const about = (s: Sel) => {
    const t = tileAt(s);
    return (s.type === 'key' ? 'Key ' : 'Touch strip ') + (s.i + 1) + ': ' + (t ? t.title || kindOf(t.press)?.name || 'No action' : 'empty');
  };

  async function drop(e: DragEvent, s: Sel) {
    e.preventDefault();
    over = '';
    const file = e.dataTransfer?.files[0];
    if (file && s.type !== 'dial') {
      const icon = await call<string>('import_picture', { data: await toBase64(file) });
      if (icon) {
        const t = tileAt(s) ?? newTile();
        Object.assign(t, { icon, icon_auto: false });
        setTile(s, t);
        S.sel = s;
      }
    } else if (S.drag?.kind) place(S.drag.kind, s, S.drag.p);
    else if (S.drag?.from && !isSame(S.drag.from, s)) move(S.drag.from, s);
    S.drag = null;
  }
  const isSame = (a: Sel, b: Sel) => a.type === b.type && a.i === b.i;

  /** Everything a control needs for selecting, dragging and dropping. */
  function bind(s: Sel) {
    return {
      onclick: () => (S.sel = s),
      ondblclick: () => {
        if (s.type === 'key') { call('press', { input: { t: 'key', i: s.i, down: true } }); call('press', { input: { t: 'key', i: s.i, down: false } }); }
        else if (s.type === 'strip') call('press', { input: { t: 'touch', i: s.i } });
        else for (const down of [true, false]) call('press', { input: { t: 'push', i: s.i, down } });
      },
      ondragstart: (e: DragEvent) => { S.drag = { from: s }; e.dataTransfer!.setData('text/plain', ''); e.dataTransfer!.effectAllowed = 'move'; },
      ondragend: () => { S.drag = null; over = ''; },
      ondragover: (e: DragEvent) => { e.preventDefault(); over = id(s); },
      ondragleave: () => over === id(s) && (over = ''),
      ondrop: (e: DragEvent) => drop(e, s),
    };
  }
  const dialText = (i: number) => {
    const d = page().dials[i];
    return d.name || (kindOf(d.right)?.name ?? kindOf(d.press)?.name ?? '');
  };
</script>

<div class="deck">
  <div class="keys">
    {#each Array(10) as _, i}
      {@const s = { type: 'key', i } as Sel}
      <button class="tile" class:sel={isSel(s)} class:over={over === id(s)} class:down={S.pressed === id(s)} draggable={!!page().keys[i]} aria-label={about(s)} {...bind(s)}>
        {#if S.tiles[i]}<img src={S.tiles[i]} alt="" draggable="false" />{/if}
        {#if !page().keys[i]}<span class="plus"><Icon name="plus" size={22} /></span>{/if}
      </button>
    {/each}
  </div>
  <div class="strip">
    {#each Array(4) as _, i}
      {@const s = { type: 'strip', i } as Sel}
      <button class="tile" class:sel={isSel(s)} class:over={over === id(s)} class:down={S.pressed === id(s)} draggable={!!page().strip[i]} aria-label={about(s)} {...bind(s)}>
        {#if S.tiles[10 + i]}<img src={S.tiles[10 + i]} alt="" draggable="false" />{/if}
        {#if !page().strip[i]}<span class="plus"><Icon name="plus" size={20} /></span>{/if}
      </button>
    {/each}
  </div>
  <div class="dials">
    {#each Array(4) as _, i}
      {@const s = { type: 'dial', i } as Sel}
      <div class="dial">
        <button class="knob" class:sel={isSel(s)} class:over={over === id(s)} class:down={S.pressed === id(s)} draggable="true" title="Scroll here to turn the knob"
          onwheel={(e) => { e.preventDefault(); call('press', { input: { t: 'turn', i, dir: e.deltaY < 0 ? 1 : -1 } }); }} aria-label="Knob {i + 1}: {dialText(i) || 'empty'}" {...bind(s)}>
          <span class="cap"></span>
        </button>
        <span class="label">{dialText(i) || 'Empty knob'}</span>
      </div>
    {/each}
  </div>
</div>

<style>
  .deck {
    background: linear-gradient(180deg, color-mix(in srgb, var(--body), #fff 9%), var(--body) 30%); border-radius: 30px; padding: 24px 24px 18px;
    width: min(100%, 640px, calc((100vh - 200px) * 1.18)); box-shadow: 0 18px 40px rgb(0 0 0 / 0.35), inset 0 1px 0 rgb(255 255 255 / 0.12); display: flex; flex-direction: column; gap: 14px;
  }
  .keys { display: grid; grid-template-columns: repeat(5, 1fr); gap: 12px; }
  .strip { display: grid; grid-template-columns: repeat(4, 1fr); gap: 4px; background: #000; border-radius: 12px; padding: 5px; }
  .dials { display: grid; grid-template-columns: repeat(4, 1fr); padding-top: 4px; }
  .tile { position: relative; padding: 0; border: 0; border-radius: 13px; overflow: hidden; aspect-ratio: 1; background: #000 !important; transition: transform 0.08s; }
  .strip .tile { aspect-ratio: 176 / 112; border-radius: 9px; }
  .tile img { width: 100%; height: 100%; display: block; pointer-events: none; }
  .plus { position: absolute; inset: 0; display: grid; place-items: center; color: #646b7a; opacity: 0.6; pointer-events: none; }
  .tile:hover .plus { opacity: 1; color: #aeb6c6; }
  .tile::after { content: ''; position: absolute; inset: 0; border-radius: inherit; box-shadow: inset 0 0 0 1px rgb(255 255 255 / 0.13); pointer-events: none; }
  .tile:hover::after { box-shadow: inset 0 0 0 2px rgb(255 255 255 / 0.3); }
  .tile.sel::after { box-shadow: inset 0 0 0 3px var(--blue); }
  .tile.over::after { box-shadow: inset 0 0 0 4px var(--green); }
  .down { transform: scale(0.94); }
  .dial { display: flex; flex-direction: column; align-items: center; gap: 7px; }
  .knob {
    width: 62px; height: 62px; border-radius: 50%; padding: 0; border: 0; position: relative;
    background: conic-gradient(from 20deg, #555b67, #2b2e35, #6a707d, #2b2e35, #555b67) !important; box-shadow: 0 5px 10px rgb(0 0 0 / 0.5);
  }
  .cap { position: absolute; inset: 6px; border-radius: 50%; background: linear-gradient(145deg, #474c57, #24272d); }
  .knob.sel { outline: 3px solid var(--blue); outline-offset: 3px; }
  .knob.over { outline: 3px solid var(--green); outline-offset: 3px; }
  .label { font-size: 12.5px; color: #aab0bd; text-align: center; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 100%; }
</style>
