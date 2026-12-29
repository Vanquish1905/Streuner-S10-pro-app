<script lang="ts">
  import { S, call, page, type Sel } from '../state.svelte';
  import { MINE, addDropped, addFiles, addLink, entries, groups, isFav, makePages, playing, put, toggleFav, tryOut, type Entry } from '../sounds';
  import Icon from './Icon.svelte';
  import IconPicker from './IconPicker.svelte';
  import Picture from './Picture.svelte';

  let tab = $state('All');
  let q = $state('');
  let chosen = $state('');
  let url = $state('');
  let [mb, busy, over, names, sure, picking, others] = $state([0, false, false, false, false, false, false]) as [number, boolean, boolean, boolean, boolean, boolean, boolean];
  let devices = $state<[string, string][]>([]);
  let shape = $state<{ file: string; secs: number; loud: number[] } | null>(null);
  let spot = $state('');

  const all = $derived(entries());
  const has = (t: string, e: Entry) => t === 'All' || (t === 'Favourites' ? isFav(e.file) : e.group === t);
  const list = $derived(all.filter((e) => (q ? (e.name + ' ' + e.group).toLowerCase().includes(q.toLowerCase().trim()) : has(tab, e))));
  const tabs = $derived([['All', 'layout-grid'], ['Favourites', 'star'], [MINE, 'file-music'], ...groups().map((g) => [g, S.sounds.find((s) => s.group === g)!.icon])]);
  const cur = $derived(all.find((e) => e.file === chosen));
  const close = () => { call('stop_sound', { file: null }); S.board = false; };

  $effect(() => { chosen; sure = false; });
  $effect(() => {
    const f = cur?.mine?.file;
    shape = null;
    if (f) call<[number, number[]]>('sound_shape', { file: f }).then((r) => r && f === chosen && (shape = { file: f, secs: r[0], loud: r[1] }));
  });
  $effect(() => { if (others) call<[string, string][]>('sound_devices').then((d) => (devices = d ?? [])); });

  const show = (s?: { file: string }) => { if (s) { chosen = s.file; tab = MINE; q = ''; } };
  async function useLink() {
    if (!url.trim() || busy) return;
    busy = true;
    const r = await addLink(url, mb > 0);
    mb = r.mb ?? 0;
    if (r.sound) { show(r.sound); url = ''; }
    busy = false;
  }
  function remove(e: Entry) {
    if (!sure) return void (sure = true);
    call('stop_sound', { file: e.file });
    S.cfg.sounds = S.cfg.sounds.filter((s) => s.file !== e.file);
    S.cfg.sound_favs = S.cfg.sound_favs.filter((f) => f !== e.file);
    chosen = '';
  }
  /** Start and end can't cross, and the whole sound needs no end. */
  function cut(which: 'start' | 'end', v: number) {
    const m = cur!.mine!;
    const top = shape!.secs;
    if (which === 'start') m.start = Math.max(0, Math.min(v, (m.end || top) - 0.1));
    else m.end = v >= top - 0.05 ? 0 : Math.max(v, m.start + 0.1);
  }
  const time = (s: number) => (s >= 60 ? `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, '0')}` : `${s.toFixed(1)} s`);
  const spots: Sel[] = [...Array.from({ length: 10 }, (_, i) => ({ type: 'key', i }) as Sel), ...Array.from({ length: 4 }, (_, i) => ({ type: 'strip', i }) as Sel)];
  const taken = (s: Sel) => !!(s.type === 'key' ? page().keys[s.i] : page().strip[s.i]);
  function drop(ev: DragEvent, s: Sel) {
    ev.preventDefault();
    ev.stopPropagation();
    const e = all.find((x) => x.file === S.drag?.p?.path);
    if (e) put(e, s);
    spot = '';
    S.drag = null;
  }
</script>

<svelte:window onkeydown={(e) => { if (e.key === 'Escape' && !picking && !S.making) close(); }} />

{#snippet pic(icon: string, size: number)}
  {#if icon.startsWith('file:')}<span class="own" style:width="{size}px" style:height="{size}px"><Picture name={icon} /></span>{:else}<Icon name={icon} {size} />{/if}
{/snippet}

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="page" class:over ondragover={(e) => { e.preventDefault(); if (!S.drag) over = true; }} ondragleave={(e) => { if (!e.relatedTarget) over = false; }}
  ondrop={async (e) => { e.preventDefault(); over = false; if (!S.drag && e.dataTransfer?.files.length) show(await addDropped(e.dataTransfer.files)); }}>
  <nav>
    <button class="back2" onclick={close}><Icon name="arrow-left" size={16} /> Back to the deck</button>
    <div class="scroll tabs">
      {#each tabs as [t, icon] (t)}
        <button class="ghost" class:on={t === tab && !q} onclick={() => { tab = t; q = ''; }}><Icon name={icon} size={16} /><span class="grow">{t}</span><small class="dim">{all.filter((e) => has(t, e)).length}</small></button>
      {/each}
    </div>
    <label class="vol"><span class="row"><span class="grow">Soundboard volume</span>{S.cfg.settings.sound_volume}%</span><input type="range" min="0" max="200" step="5" bind:value={S.cfg.settings.sound_volume} /></label>
    <button class:on={others} onclick={() => (others = !others)}><Icon name="mic-vocal" size={16} /><span class="grow left">Let others hear</span>{#if S.cfg.settings.sound_out}<Icon name="check" size={15} />{/if}</button>
  </nav>

  <section class="mid">
    <div class="row top">
      <input class="grow" type="search" placeholder="Search sounds" bind:value={q} />
      <button disabled={!S.playing.length} onclick={() => call('stop_sound', { file: null })}><Icon name="square" size={14} /> Stop</button>
      <button class="main" onclick={async () => show(await addFiles())}><Icon name="plus" size={16} /> Add files</button>
    </div>
    <form class="row top" onsubmit={(e) => { e.preventDefault(); useLink(); }}>
      <input class="grow" placeholder="…or paste a link, and only its sound is added" aria-label="Link to a video or sound" bind:value={url} oninput={() => (mb = 0)} />
      <button disabled={!url.trim() || busy}><Icon name="link" size={15} /> {busy ? 'One moment…' : mb ? 'Download' : 'Get the sound'}</button>
    </form>
    {#if mb}<p class="note">This needs free helper programs (FFmpeg, yt-dlp{url.includes('youtu') ? ', Deno' : ''}). Download them once, about {mb} MB?</p>{/if}
    {#if others}
      <div class="card">
        <b>Let others hear it, for example in Discord</b>
        <select aria-label="Also play sounds on" bind:value={S.cfg.settings.sound_out}>
          <option value="">Off, only I hear them</option>
          {#if S.linux}<option value="virtual">S10 Studio Microphone (your voice and the sounds)</option>{/if}
          {#each devices as [id, name]}<option value={id}>{name}</option>{/each}
          {#if S.cfg.settings.sound_out && S.cfg.settings.sound_out !== 'virtual' && !devices.some((d) => d[0] === S.cfg.settings.sound_out)}<option value={S.cfg.settings.sound_out}>Not connected right now</option>{/if}
        </select>
        {#if S.linux}
          <p class="dim small">Choose <b>S10 Studio Microphone</b> here and then as the input device in Discord or your game. It exists while this app runs.</p>
        {:else}
          <ol class="dim small"><li>Windows needs a virtual cable for this. <b>VB-CABLE</b> is free: install it from vb-audio.com/Cable and restart.</li>
            <li>Choose <b>CABLE Input</b> here, and <b>CABLE Output</b> as the input device in Discord.</li>
            <li>So they still hear your voice: open Windows' <b>More sound settings</b>, then <b>Recording</b>, your microphone, <b>Listen</b>. Turn on <b>Listen to this device</b> and play it through <b>CABLE Input</b>.</li></ol>
        {/if}
        <p class="dim small">If sounds are cut off in Discord, turn off its noise suppression. Trying out sounds on this page is never heard by others.</p>
      </div>
    {/if}
    <div class="scroll grid">
      {#each list as e (e.file)}
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div class="snd" class:sel={e.file === chosen} class:live={playing(e.file)} draggable="true"
          ondragstart={(d) => { S.drag = { kind: 'sound.play', p: { path: e.file } }; d.dataTransfer!.setData('text/plain', ''); d.dataTransfer!.effectAllowed = 'copyMove'; }} ondragend={() => { S.drag = null; spot = ''; }}>
          <button class="face ghost" title={e.name} onclick={() => { chosen = e.file; tryOut(e.file); }}>
            <span class="ic">{@render pic(playing(e.file) ? 'square' : e.icon, 22)}</span>
            <span class="nm">{e.name}</span><small class="dim">{time(e.secs)}</small>
          </button>
          <button class="star icon ghost" class:fav={isFav(e.file)} title="Favourite" aria-label="Favourite" aria-pressed={isFav(e.file)} onclick={() => toggleFav(e.file)}><Icon name="star" size={15} /></button>
        </div>
      {:else}
        <p class="dim none">{q ? `Nothing matches "${q}".` : tab === 'Favourites' ? 'Click the star on a sound to find it here.' : 'Add files, drop them here, or paste a link above.'}</p>
      {/each}
    </div>
  </section>

  <aside class="scroll">
    {#if cur}
      <div class="row"><span class="big">{@render pic(cur.icon, 30)}</span>
        {#if cur.mine}<input class="grow" aria-label="Name" bind:value={cur.mine.name} />{:else}<h2 class="grow">{cur.name}</h2>{/if}</div>
      <div class="row">
        <button class="grow" onclick={() => tryOut(cur.file)}><Icon name={playing(cur.file) ? 'square' : 'play'} size={15} /> {playing(cur.file) ? 'Stop' : 'Try it'}</button>
        <button class="grow" onclick={() => toggleFav(cur.file)}><span class:fav={isFav(cur.file)}><Icon name="star" size={15} /></span> Favourite</button>
      </div>
      <h3>Put it on a key</h3>
      <div class="keys">
        {#each spots as s}
          {@const id = s.type + s.i}
          <button class={s.type} class:hit={spot === id} title="{s.type === 'key' ? 'Key' : 'Touch strip'} {s.i + 1}{taken(s) ? ' (replaces what is there)' : ''}" aria-label="Put it on {s.type === 'key' ? 'key' : 'touch strip'} {s.i + 1}"
            onclick={() => put(cur, s)} ondragover={(d) => { d.preventDefault(); spot = id; }} ondragleave={() => (spot = '')} ondrop={(d) => drop(d, s)}>
            {#if taken(s) && S.tiles[(s.type === 'key' ? 0 : 10) + s.i]}<img src={S.tiles[(s.type === 'key' ? 0 : 10) + s.i]} alt="" draggable="false" />{:else}<Icon name="plus" size={14} />{/if}</button>
        {/each}
      </div>
      <p class="dim small">Page "{page().name}". You can also drag sounds here.</p>
      {#if cur.mine}
        {@const m = cur.mine}
        <h3>Adjust it</h3>
        {#if shape}
          {@const w = shape}
          <div class="wave">
            <svg viewBox="0 0 {w.loud.length} 60" preserveAspectRatio="none" aria-hidden="true">
              {#each w.loud as l, i}{@const t = (i / w.loud.length) * w.secs}<rect x={i} y={30 - Math.max(1, l * 29)} width="0.7" height={Math.max(2, l * 58)} class:off={t < m.start || t > (m.end || w.secs)} />{/each}
            </svg>
          </div>
          <label class="field"><span class="row"><span class="grow">Starts at</span>{time(m.start)}</span><input type="range" min="0" max={w.secs} step="0.05" value={m.start} oninput={(e) => { cut('start', +e.currentTarget.value); e.currentTarget.value = String(m.start); }} /></label>
          <label class="field"><span class="row"><span class="grow">Ends at</span>{time(m.end || w.secs)}</span><input type="range" min="0" max={w.secs} step="0.05" value={m.end || w.secs} oninput={(e) => { cut('end', +e.currentTarget.value); e.currentTarget.value = String(m.end || w.secs); }} /></label>
        {/if}
        <label class="field"><span class="row"><span class="grow">Volume</span>{m.volume}%</span><input type="range" min="0" max="200" step="5" bind:value={m.volume} /></label>
        <div class="row"><button class="grow" onclick={() => (picking = true)}><Icon name="image" size={15} /> Icon</button>
          <button class="grow danger" onclick={() => remove(cur)}><Icon name="trash" size={15} /> {sure ? 'Click again' : 'Delete'}</button></div>
      {/if}
    {:else}
      <div class="empty"><Icon name="megaphone" size={32} /><h2>Your soundboard</h2><p class="dim">Click a sound to hear it, then put it on a key.</p></div>
    {/if}
    {#if list.length && (tab !== 'All' || q)}
      <h3 class="end">Whole pages at once</h3>
      <label class="row"><input type="checkbox" bind:checked={names} /> Show names on the keys</label>
      <button onclick={() => makePages(list, names)}><Icon name="layout-grid" size={15} /> {list.length > 10 ? `Make ${Math.min(10, Math.ceil(list.length / 10))} pages` : 'Make a page'} from this list</button>
    {/if}
    <p class="dim small end">The ready-made sounds were made for this app, and you may use them in videos and streams. Sounds from links usually belong to someone, so ask or check before you publish them.</p>
  </aside>
  {#if over}<div class="dropping"><Icon name="file-music" size={40} /><b>Drop to add these sounds</b></div>{/if}
</div>
{#if picking && cur?.mine}<IconPicker onclose={() => (picking = false)} onpick={(i) => { cur.mine!.icon = i; picking = false; }} />{/if}

<style>
  .page { flex: 1; display: flex; min-height: 0; position: relative; }
  nav { width: 214px; flex: none; display: flex; flex-direction: column; gap: 10px; padding: 12px; background: var(--side); border-right: 1px solid var(--line); }
  .tabs { flex: 1; display: flex; flex-direction: column; gap: 2px; }
  .tabs button { justify-content: flex-start; text-align: left; flex: none; }
  .on { background: var(--hover); font-weight: 600; }
  .left { text-align: left; }
  .vol, .field { display: flex; flex-direction: column; gap: 4px; }
  .mid { flex: 1; display: flex; flex-direction: column; gap: 10px; padding: 12px 0 0 14px; }
  .top, .mid > p, .card { margin-right: 14px; }
  .grid { flex: 1; display: grid; grid-template-columns: repeat(auto-fill, minmax(142px, 1fr)); grid-auto-rows: 96px; gap: 9px; padding: 2px 14px 14px 2px; align-content: start; }
  .snd { position: relative; background: var(--card); border: 1px solid var(--line); border-radius: 11px; }
  .snd.sel { border-color: var(--blue); box-shadow: 0 0 0 1px var(--blue); }
  .snd.live { background: color-mix(in srgb, var(--green) 16%, var(--card)); }
  .live .ic { color: var(--green); }
  .face { width: 100%; height: 100%; flex-direction: column; gap: 3px; padding: 8px; border-radius: 10px; }
  .nm { max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-weight: 550; }
  .star { position: absolute; top: 3px; right: 3px; width: 28px; height: 28px; opacity: 0; color: var(--dim); }
  .snd:hover .star, .star:focus-visible, .star.fav { opacity: 1; }
  .fav { color: var(--yellow); }
  .fav :global(svg) { fill: currentColor; }
  .none { grid-column: 1 / -1; padding: 30px; text-align: center; }
  .card { display: flex; flex-direction: column; gap: 8px; background: var(--card); border: 1px solid var(--line); border-radius: 11px; padding: 12px; }
  .card ol { margin: 0; padding-left: 18px; }
  aside { width: 280px; flex: none; display: flex; flex-direction: column; gap: 11px; padding: 14px; background: var(--side); border-left: 1px solid var(--line); }
  .big { width: 52px; height: 52px; border-radius: 12px; background: var(--card); display: grid; place-items: center; flex: none; }
  .own { display: grid; place-items: center; }
  .keys { display: grid; grid-template-columns: repeat(20, 1fr); gap: 5px; background: var(--body); border-radius: 12px; padding: 9px; }
  .keys button { padding: 0; overflow: hidden; border-radius: 7px; background: #16181d; border-color: #2c3038; color: #7d8494; }
  .keys .key { grid-column: span 4; aspect-ratio: 1; }
  .keys .strip { grid-column: span 5; aspect-ratio: 1.6; }
  .keys img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .keys button:hover, .keys .hit { border-color: var(--blue); box-shadow: 0 0 0 1px var(--blue); }
  aside > * { flex: none; }
  .wave { height: 60px; background: var(--bg); border-radius: 8px; overflow: hidden; }
  .wave svg { width: 100%; height: 100%; display: block; }
  rect { fill: var(--blue); }
  rect.off { fill: var(--dim); opacity: 0.35; }
  .empty { display: flex; flex-direction: column; align-items: center; text-align: center; gap: 8px; padding: 40px 10px 20px; }
  .end { padding-top: 11px; border-top: 1px solid var(--line); }
  .dropping { position: absolute; inset: 8px; z-index: 5; border: 2px dashed var(--blue); border-radius: 14px; background: color-mix(in srgb, var(--bg) 85%, transparent); display: grid; place-content: center; justify-items: center; gap: 10px; pointer-events: none; }
</style>
