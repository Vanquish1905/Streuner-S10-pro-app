<script lang="ts">
  import { S, clear, copy, dialFor, kindOf, newAction, newTile, page, paste, setTile, tileAt, type Action, type Dial, type Tile } from '../state.svelte';
  import ActionEditor from './ActionEditor.svelte';
  import ActionPicker from './ActionPicker.svelte';
  import Icon from './Icon.svelte';
  import IconPicker from './IconPicker.svelte';

  const tile = $derived(S.sel && S.sel.type !== 'dial' ? tileAt(S.sel) : null);
  const dial = $derived(S.sel?.type === 'dial' ? page().dials[S.sel.i] : null);
  let picking = $state<null | { set: (a: Action) => void; none: boolean }>(null);
  let iconFor = $state<null | 'icon' | 'icon_on'>(null);
  let tab = $state<'press' | 'hold'>('press');
  $effect(() => { S.sel; tab = 'press'; });

  const name = $derived(!S.sel ? '' : S.sel.type === 'key' ? `Key ${S.sel.i + 1}` : S.sel.type === 'strip' ? `Touch strip ${S.sel.i + 1}` : `Knob ${S.sel.i + 1}`);
  const none = { kind: '' };
  const PRESETS: [string, string, string][] = [
    ['Volume', 'volume-2', 'vol.up'], ['Mic level', 'mic', 'mic.up'], ['App volume', 'sliders-vertical', 'vol.app'], ['Discord sound', 'brand:discord', 'discord.output'],
    ['Tracks', 'skip-forward', 'media.play'], ['Scroll', 'mouse', 'mouse.scroll'], ['Pages', 'sticky-note', 'page.next'], ['Brightness', 'sun', 'deck.brightness'],
  ];
  const ROWS: [keyof Dial, string, string][] = [['left', 'Turn left', 'rotate-ccw'], ['right', 'Turn right', 'rotate-cw'], ['press', 'Press', 'circle-dot']];
  function setAction(t: Tile, which: 'press' | 'hold', a: Action) {
    if (which === 'press' && a.kind !== t.press.kind && t.icon_auto) Object.assign(t, { icon: '', icon_auto: false });
    t[which] = a;
  }
  const preview = $derived(S.sel?.type === 'key' ? S.tiles[S.sel.i] : S.sel?.type === 'strip' ? S.tiles[10 + S.sel.i] : '');
</script>

{#snippet pickButton(a: Action, set: (a: Action) => void, none = false)}
  <button class="pick" onclick={() => (picking = { set, none })}>
    <Icon name={kindOf(a)?.icon ?? 'plus'} size={17} /><span class="grow">{kindOf(a)?.name ?? 'Choose an action'}</span><span class="dim small">Change</span>
  </button>
{/snippet}

<aside>
  {#if !S.sel}
    <div class="empty">
      <Icon name="mouse-pointer-click" size={34} />
      <h2>Pick a key to edit</h2>
      <p class="dim">Click a key, a touch strip field or a knob. Double-click to try it out.</p>
    </div>
  {:else}
    <header>
      <h2 class="grow">{name}</h2>
      <button class="icon ghost" title="Copy (Ctrl+C)" aria-label="Copy" onclick={copy} disabled={!tile && !dial}><Icon name="copy" size={16} /></button>
      <button class="icon ghost" title="Paste (Ctrl+V)" aria-label="Paste" onclick={paste} disabled={!S.clip}><Icon name="clipboard-paste" size={16} /></button>
      <button class="icon ghost danger" title="Clear (Delete)" aria-label="Clear" onclick={() => clear()} disabled={!tile && !dial}><Icon name="trash" size={16} /></button>
    </header>
    <div class="scroll body">
      {#if dial}
        <h3>Quick setup</h3>
        <div class="presets">{#each PRESETS as [n, ic, k]}<button onclick={() => (page().dials[S.sel!.i] = dialFor(k))}><Icon name={ic} size={16} />{n}</button>{/each}</div>
        {#each ROWS as [k, label, ic]}
          <section>
            <h3 class="row"><Icon name={ic} size={15} /> {label}</h3>
            {@render pickButton(dial[k], (a) => (dial[k] = a), true)}
            <ActionEditor action={dial[k]} onset={(a) => (dial[k] = a)} />
          </section>
        {/each}
      {:else if !tile}
        <p class="dim">This field is empty. Drag an action here from the left, or choose one now.</p>
        <button class="main" onclick={() => (picking = { set: (a) => setTile(S.sel!, { ...newTile(), press: a }), none: false })}><Icon name="plus" size={16} /> Choose an action</button>
      {:else}
        <div class="look">
          <button class="shot" class:wide={S.sel.type === 'strip'} title="Change icon" aria-label="Change icon" onclick={() => (iconFor = 'icon')}><img src={preview} alt="" /></button>
          <div class="grow col tight">
            <textarea rows="1" class="title" aria-label="Title" placeholder="Title" bind:value={tile.title}></textarea>
            <div class="row"><button class="grow" onclick={() => (iconFor = 'icon')}><Icon name="image" size={16} /> Icon</button>
              {#if tile.icon}<button class="icon" title="Use the standard icon" aria-label="Use the standard icon" onclick={() => Object.assign(tile, { icon: '', icon_auto: false })}><Icon name="undo-2" size={15} /></button>{/if}</div>
          </div>
        </div>
        {#if S.sel.type === 'key'}
          <div class="tabs"><button class:on={tab === 'press'} onclick={() => (tab = 'press')}>When pressed</button><button class:on={tab === 'hold'} onclick={() => (tab = 'hold')}>When held</button></div>
        {/if}
        {#key S.sel.type + S.sel.i + tab + tile[tab].kind}
          {#if tab === 'hold'}<p class="dim small">Optional: a second action that runs when you hold the key for half a second.</p>{/if}
          {@render pickButton(tile[tab], (a) => setAction(tile, tab, a), tab === 'hold')}
          <ActionEditor action={tile[tab]} tile={tab === 'press' ? tile : undefined} onset={(a) => setAction(tile, tab, a)} />
        {/key}
        <details>
          <summary>Appearance</summary>
          <div class="col">
            <div class="row"><label class="field"><span>Key color</span><input type="color" bind:value={tile.bg} /></label>
              <label class="field"><span>Icon</span><input type="color" value={tile.icon_color || '#ffffff'} oninput={(e) => (tile.icon_color = e.currentTarget.value)} /></label>
              <label class="field"><span>Text</span><input type="color" bind:value={tile.title_color} /></label></div>
            <label class="field"><span>Icon size</span><input type="range" min="40" max="200" step="5" bind:value={tile.icon_scale} /></label>
            <label class="field"><span>Text size</span><input type="range" min="10" max="36" bind:value={tile.title_size} /></label>
            <label class="field"><span>Text position</span><select bind:value={tile.title_pos}><option value="bottom">Bottom</option><option value="middle">Middle, over the icon</option><option value="top">Top</option></select></label>
            {#if kindOf(tile.press)?.icon_on}
              <div class="row"><span class="grow">Icon while on or muted</span><button onclick={() => (iconFor = 'icon_on')}>{tile.icon_on ? 'Change' : 'Choose'}</button>
                {#if tile.icon_on}<button class="ghost" onclick={() => (tile.icon_on = '')}>Reset</button>{/if}</div>
            {/if}
          </div>
        </details>
      {/if}
    </div>
  {/if}
</aside>
{#if picking}<ActionPicker none={picking.none} onclose={() => (picking = null)} onpick={(k) => { picking!.set(k ? newAction(k) : none); picking = null; }} />{/if}
{#if iconFor && tile}<IconPicker onclose={() => (iconFor = null)} onpick={(i) => { tile[iconFor!] = i; if (iconFor === 'icon') tile.icon_auto = false; iconFor = null; }} />{/if}

<style>
  aside { background: var(--side); border-left: 1px solid var(--line); width: 318px; flex: none; display: flex; flex-direction: column; }
  header { display: flex; align-items: center; gap: 2px; padding: 10px 10px 10px 16px; border-bottom: 1px solid var(--line); }
  .body { padding: 16px; display: flex; flex-direction: column; gap: 14px; flex: 1; }
  .body > :global(*) { flex: none; }
  .empty { margin: auto; padding: 24px; text-align: center; display: flex; flex-direction: column; align-items: center; gap: 10px; }
  .pick { width: 100%; text-align: left; justify-content: flex-start; padding: 9px 12px; }
  .look { display: flex; gap: 12px; align-items: flex-start; }
  .shot { width: 84px; height: 84px; padding: 0; overflow: hidden; border-radius: 12px; flex: none; background: #000; }
  .shot.wide { width: 120px; height: 76px; }
  .shot img { width: 100%; height: 100%; display: block; }
  .tight { gap: 8px; }
  .title { min-height: 0; resize: none; field-sizing: content; }
  .tabs { display: flex; background: var(--bg); border-radius: 9px; padding: 3px; }
  .tabs button { flex: 1; border: 0; background: none; padding: 5px; }
  .tabs .on { background: var(--card); font-weight: 600; }
  .presets { display: grid; grid-template-columns: 1fr 1fr; gap: 6px; }
  .presets button { justify-content: flex-start; padding: 7px 9px; }
  section { display: flex; flex-direction: column; gap: 10px; border-top: 1px solid var(--line); padding-top: 14px; }
  summary { cursor: pointer; font-weight: 600; padding: 4px 0; }
  details { border-top: 1px solid var(--line); padding-top: 10px; }
  details .col { padding-top: 10px; }
</style>
