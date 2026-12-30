<script lang="ts">
  import { open } from '@tauri-apps/plugin-dialog';
  import { S, applyApp, applyFavicon, call, kindOf, newAction, newPage, newTile, page, profile, goto, type Action, type FieldDef, type Tile } from '../state.svelte';
  import ActionPicker from './ActionPicker.svelte';
  import AppPicker from './AppPicker.svelte';
  import Hotkey from './Hotkey.svelte';
  import Entity from './Entity.svelte';
  import Icon from './Icon.svelte';
  import Macro from './Macro.svelte';
  import OwnKey from './OwnKey.svelte';
  import SoundField from './SoundField.svelte';
  import Point from './Point.svelte';
  import Self from './ActionEditor.svelte';

  /** `tile` is set for the main action of a key: apps and websites then also set its icon. */
  let { action, tile, onset, depth = 0, steps = false }:
    { action: Action; tile?: Tile; onset: (a: Action) => void; depth?: number; steps?: boolean } = $props();
  const kind = $derived(kindOf(action));
  const p = $derived(action.p ?? {});
  let picking = $state<string | null>(null);
  let outs = $state<{ id: string; name: string }[]>([]);
  let ins = $state<{ id: string; name: string }[]>([]);
  let sounding = $state<string[]>([]);
  let webs = $state<{ id: string; name: string }[]>([]);
  let busy = $state(false);

  const set = (k: string, v: any) => onset({ ...action, p: { ...p, [k]: v } });
  const val = (f: FieldDef) => p[f.k] ?? f.default ?? '';

  const visible = (f: FieldDef) => {
    if (action.kind === 'game.own' && f.k === 'name' && tile) return false; // the title is the name
    if (f.os && !S.linux) return false;
    const [k, v] = f.show?.split('=') ?? [];
    return !k || String(val(kind!.fields.find((x) => x.k === k)!)) === v;
  };
  /** Values that are sent somewhere wait until the user is done typing. */
  const typing = (f: FieldDef) => ({
    oninput: (e: any) => f.lazy || set(f.k, e.currentTarget.value),
    onchange: (e: any) => f.lazy && set(f.k, e.currentTarget.value),
  });

  $effect(() => {
    const t = kind?.fields.map((f) => f.type) ?? [];
    if (t.includes('audio_out')) call('audio_devices', { input: false }).then((d) => (outs = d ?? []));
    if (t.includes('browser')) call('browsers').then((d) => (webs = d ?? []));
    if (t.includes('audio_in')) call('audio_devices', { input: true }).then((d) => (ins = d ?? []));
    if (t.includes('audio_app')) call('audio_apps').then((d) => (sounding = d ?? []));
  });

  async function browse(f: FieldDef) {
    const r = await open({ directory: f.type === 'folder' });
    if (r) set(f.k, r);
  }
  async function site() {
    if (!tile) return;
    busy = true;
    const url = String(p.url ?? '');
    await applyFavicon(tile, url);
    busy = false;
  }
  function list(f: FieldDef): Action[] { return val(f) || []; }
  function step(f: FieldDef, i: number, a: Action | null, to = i) {
    const l = [...list(f)];
    const [old] = l.splice(i, 1);
    if (a || to !== i) l.splice(to, 0, a ?? old);
    set(f.k, l);
  }
  const folders = $derived(profile().pages.filter((x) => x.parent));
  function addFolder(f: FieldDef) {
    const n = newPage('New folder', page().id);
    n.keys[0] = newTile('folder.back');
    profile().pages.push(n);
    set(f.k, n.id);
  }
</script>

{#if kind?.desc}<p class="dim small">{kind.desc}</p>{/if}
{#if action.kind === 'game.own' && tile && !tile.title}<p class="note">Type a title above, such as Map. It is also the name of this key.</p>{/if}
{#if kind?.bind}
  <p class="note">Once per PC: in Discord's settings, open <b>Keybinds</b>, add <b>{kind.bind}</b>, click <b>Record</b> and press this deck key. <button class="link" onclick={() => (S.settings = 'discord')}>Show me how</button></p>
{:else if action.kind.startsWith('obs.') && !S.services.obs.connected}
  <p class="note">OBS isn't connected yet. <button class="link" onclick={() => (S.settings = 'obs')}>Connect it</button></p>
{/if}
{#if action.kind.startsWith('ha.') && (!S.cfg.settings.ha_url || !S.secrets.ha_token)}
  <p class="note">Home Assistant isn't set up yet. <button class="link" onclick={() => (S.settings = 'ha')}>Set it up</button></p>
{/if}
{#each (kind?.fields ?? []).filter(visible) as f (f.k)}
  {#if f.type === 'bool'}
    <label class="row"><input type="checkbox" checked={!!val(f)} onchange={(e) => set(f.k, e.currentTarget.checked)} /> {f.label}</label>
  {:else}
    <div class="field">
      <span>{f.label}</span>
      {#if f.type === 'hotkey'}<Hotkey value={val(f)} onchange={(v) => set(f.k, v)} />
      {:else if f.type === 'textarea'}<textarea value={val(f)} {...typing(f)}></textarea>
      {:else if f.type === 'macro'}<Macro value={val(f) || []} onset={(v) => set(f.k, v)} />
      {:else if f.type === 'point'}<Point x={p[f.k] ?? 0} y={p[f.k.replace('x', 'y')] ?? 0} onset={(x, y) => onset({ ...action, p: { ...p, [f.k]: x, [f.k.replace('x', 'y')]: y } })} />
      {:else if f.type === 'own_key'}<OwnKey value={val(f)} name={tile ? tile.title : String(p.name ?? '')} onset={(v) => set(f.k, v)} />
      {:else if f.type === 'color'}<input type="color" value={val(f)} oninput={(e) => set(f.k, e.currentTarget.value)} />
      {:else if f.type === 'datetime'}<input type="datetime-local" value={val(f)} onchange={(e) => set(f.k, e.currentTarget.value)} />
      {:else if f.type === 'ha_entity'}<Entity value={val(f)} domains={f.domains ?? ''} onpick={(id) => set(f.k, id)} />
      {:else if f.type === 'number'}
        <input type="number" step="any" min={f.min} max={f.max} value={val(f)} oninput={(e) => e.currentTarget.value !== '' && set(f.k, +e.currentTarget.value)} />
      {:else if f.type === 'select'}
        <select value={val(f)} onchange={(e) => set(f.k, e.currentTarget.value)}>{#each f.options ?? [] as [v, l]}<option value={v}>{l}</option>{/each}</select>
      {:else if f.type === 'url'}
        <div class="row">
          <input placeholder="youtube.com" value={val(f)} oninput={(e) => set(f.k, e.currentTarget.value)} onchange={site} />
          {#if tile}<button class="icon" title="Get the site's logo again" aria-label="Get the site's logo again" disabled={busy || !val(f)}
            onclick={() => { tile.icon = ''; tile.icon_auto = false; site(); }}><Icon name={busy ? 'loader' : 'refresh-cw'} size={15} /></button>{/if}
        </div>
      {:else if f.type === 'browser'}
        <select value={val(f)} onchange={(e) => set(f.k, e.currentTarget.value)}>
          <option value="">My standard browser</option>
          {#each webs as b (b.id)}<option value={b.id}>{b.name}</option>{/each}
          {#if val(f) && !webs.some((b) => b.id === val(f))}<option value={val(f)}>No longer installed</option>{/if}
        </select>
      {:else if f.type === 'app'}
        <AppPicker value={val(f)} onpick={(a) => { const old = String(p.app_name ?? ''); onset({ ...action, p: { ...p, app: a.id, app_name: a.name } }); if (tile) applyApp(tile, a, old); }} />
      {:else if f.type === 'sound'}<SoundField value={val(f)} onset={(v) => set(f.k, v)} />
      {:else if ['file', 'folder'].includes(f.type)}
        <div class="row"><input value={val(f)} oninput={(e) => set(f.k, e.currentTarget.value)} /><button onclick={() => browse(f)}>Browse</button></div>
      {:else if f.type === 'page' || f.type === 'folder_page'}
        <select value={val(f)} onchange={(e) => set(f.k, e.currentTarget.value)}>
          <option value="">Choose…</option>
          {#each f.type === 'page' ? profile().pages : folders as x}<option value={x.id}>{x.name}</option>{/each}
        </select>
        {#if f.type === 'folder_page'}<div class="row">
          {#if val(f)}<button class="grow" onclick={() => goto(S.profile, val(f))}><Icon name="folder-open" size={15} /> Open folder</button>{/if}
          <button class="grow" onclick={() => addFolder(f)}><Icon name="plus" size={15} /> New folder</button></div>{/if}
      {:else if f.type === 'profile'}
        <select value={val(f)} onchange={(e) => set(f.k, e.currentTarget.value)}><option value="">Choose…</option>{#each S.cfg.profiles as x}<option value={x.id}>{x.name}</option>{/each}</select>
      {:else if f.type === 'audio_out' || f.type === 'audio_in'}
        <select value={val(f)} onchange={(e) => set(f.k, e.currentTarget.value)}><option value="">Choose…</option>{#each f.type === 'audio_out' ? outs : ins as d}<option value={d.id}>{d.name}</option>{/each}</select>
      {:else if f.type === 'audio_app'}
        <input list="sounding" placeholder="Spotify" value={val(f)} oninput={(e) => set(f.k, e.currentTarget.value)} />
        <datalist id="sounding">{#each sounding as a}<option value={a}></option>{/each}</datalist>
        {#if sounding.length}<div class="chips">{#each sounding as a}<button class="small" onclick={() => set(f.k, a)}>{a}</button>{/each}</div>{/if}
      {:else if f.type === 'obs_scene' && S.services.obs.connected}
        <select value={val(f)} onchange={(e) => set(f.k, e.currentTarget.value)}><option value="">Choose…</option>{#each S.services.obs.scenes as x}<option>{x}</option>{/each}</select>
      {:else if f.type === 'obs_input' && S.services.obs.connected}
        <select value={val(f)} onchange={(e) => set(f.k, e.currentTarget.value)}><option value="">Choose…</option>{#each Object.keys(S.services.obs.inputs) as x}<option>{x}</option>{/each}</select>
      {:else if f.type === 'steps'}
        {#each list(f) as a, i}
          <div class="step">
            <div class="row">
              <Icon name={kindOf(a)?.icon ?? 'circle-question-mark'} size={16} /><b class="grow">{kindOf(a)?.name}</b>
              <button class="icon ghost" title="Move up" aria-label="Move up" disabled={!i} onclick={() => step(f, i, null, i - 1)}><Icon name="arrow-up" size={14} /></button>
              <button class="icon ghost" title="Move down" aria-label="Move down" disabled={i === list(f).length - 1} onclick={() => step(f, i, null, i + 1)}><Icon name="arrow-down" size={14} /></button>
              <button class="icon ghost" title="Remove" aria-label="Remove" onclick={() => step(f, i, null)}><Icon name="x" size={14} /></button>
            </div>
            <Self action={a} depth={depth + 1} onset={(x) => step(f, i, x)} />
          </div>
        {/each}
        <button onclick={() => (picking = f.k)}><Icon name="plus" size={15} /> Add a step</button>
      {:else if f.type === 'action'}
        {@const a = val(f) as Action}
        <button class="pick" onclick={() => (picking = f.k)}><Icon name={kindOf(a)?.icon ?? 'plus'} size={16} /><span class="grow">{kindOf(a)?.name ?? 'Choose an action'}</span></button>
        {#if a?.kind}<div class="step"><Self action={a} depth={depth + 1} onset={(x) => set(f.k, x)} /></div>{/if}
      {:else}<input value={val(f)} {...typing(f)} />{/if}
      {#if f.help}<small class="dim">{f.help}</small>{/if}
    </div>
  {/if}
  {#if picking === f.k}
    <ActionPicker steps={f.type === 'steps'} nested onclose={() => (picking = null)}
      onpick={(k) => { picking = null; set(f.k, f.type === 'steps' ? [...list(f), newAction(k)] : newAction(k)); }} />
  {/if}
{/each}

<style>
  .note { background: color-mix(in srgb, var(--yellow) 16%, transparent); border-radius: 8px; padding: 8px 10px; font-size: 13px; }
  .step { background: var(--bg); border-radius: 10px; padding: 8px 10px; display: flex; flex-direction: column; gap: 10px; }
  .step :global(input:not([type='checkbox'], [type='range'])), .step :global(select), .step :global(textarea) { background-color: var(--card); }
  .step:not(:has(> :nth-child(1))) { display: none; }
  .chips { display: flex; flex-wrap: wrap; gap: 5px; }
  .chips button { padding: 3px 9px; }
  .pick { justify-content: flex-start; text-align: left; }
  small { font-size: 12.5px; }
</style>
