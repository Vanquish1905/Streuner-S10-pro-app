<script lang="ts">
  import { open, save } from '@tauri-apps/plugin-dialog';
  import { S, boot, call, changed, clear, clone, copy, goto, hist, newPage, newTile, page, paste, profile, toast, travel, uid, type Page, type Profile } from './state.svelte';
  import Deck from './ui/Deck.svelte';
  import Icon from './ui/Icon.svelte';
  import Inspector from './ui/Inspector.svelte';
  import Library from './ui/Library.svelte';
  import Crop from './ui/Crop.svelte';
  import Backgrounds from './ui/Backgrounds.svelte';
  import Soundboard from './ui/Soundboard.svelte';
  import Settings from './ui/Settings.svelte';
  import Templates from './ui/Templates.svelte';

  let failed = $state('');
  let menu = $state<'' | 'profile' | 'page'>('');
  let sure = $state('');
  let running = $state<string[]>([]);
  $effect(() => { if (menu === 'profile') call<string[]>('running_apps').then((r) => (running = r ?? [])); });
  boot().catch((e) => (failed = String(e)));

  $effect(() => { if (S.ready) changed(JSON.stringify(S.cfg)); });
  $effect(() => { if (S.ready) document.documentElement.dataset.theme = S.cfg.settings.theme; });
  $effect(() => { menu; sure = ''; });

  const cur = $derived(S.ready ? profile() : null!);
  const now = $derived(S.ready ? page() : null!);
  const level = $derived(S.ready ? profile().pages.filter((p) => p.parent === page().parent) : []);
  const trail = $derived.by(() => {
    const t: Page[] = [];
    for (let p: Page | undefined = page(); p?.parent && t.length < 20; p = profile().pages.find((x) => x.id === p!.parent)) t.unshift(p);
    return t;
  });
  function addPage() {
    const p = newPage(page().parent ? 'New folder page' : `Page ${level.length + 1}`, page().parent);
    if (p.parent) p.keys[0] = newTile('folder.back');
    profile().pages.push(p);
    goto(S.profile, p.id);
  }
  function removePage() {
    const gone = new Set([page().id]);
    for (let n = 0; n !== gone.size;) { n = gone.size; for (const p of profile().pages) if (p.parent && gone.has(p.parent)) gone.add(p.id); }
    const next = page().parent ?? profile().pages.find((p) => !p.parent && !gone.has(p.id))!.id;
    const pr = profile();
    goto(S.profile, next);
    pr.pages = pr.pages.filter((p) => !gone.has(p.id));
    menu = '';
  }
  function addProfile(copyFrom?: Profile) {
    const p: Profile = copyFrom ? { ...clone(copyFrom), id: uid(), name: copyFrom.name + ' copy' } : { id: uid(), name: 'New profile', apps: [], pages: [newPage('Home')] };
    S.cfg.profiles.push(p);
    goto(p.id, p.pages[0].id);
  }
  function removeProfile() {
    const id = S.profile;
    const next = S.cfg.profiles.find((p) => p.id !== id)!;
    goto(next.id, next.pages[0].id);
    S.cfg.profiles = S.cfg.profiles.filter((p) => p.id !== id);
    menu = '';
  }
  async function exportProfile() {
    const path = await save({ defaultPath: `${profile().name}.s10profile`, filters: [{ name: 'S10 profile', extensions: ['s10profile'] }] });
    const left = path ? await call<number>('export_profile', { id: S.profile, path }) : undefined;
    if (left) toast(`Profile exported without ${left === 1 ? 'one video that is' : `${left} videos that are`} too big to share`, true);
    else if (left === 0) toast('Profile exported', true);
  }
  async function importProfile() {
    const path = await open({ filters: [{ name: 'S10 profile', extensions: ['s10profile'] }] });
    const r = path && (await call('import_profile', { path }));
    if (!r) return;
    S.cfg.sounds.push(...r.sounds);
    S.cfg.profiles.push(r.profile);
    goto(r.profile.id, r.profile.pages[0].id);
    if (r.risky) toast('This profile can start programs or type text. Check its keys before you use them.');
    menu = '';
  }
  function keys(e: KeyboardEvent) {
    if ((e.target as HTMLElement).matches('input, textarea, select') || document.querySelector('.modal') || S.board || !S.ready) return;
    const k = e.key.toLowerCase();
    if (e.ctrlKey && k === 'c') copy();
    else if (e.ctrlKey && k === 'v') paste();
    else if (e.ctrlKey && k === 'x') { copy(); clear(); }
    else if (e.ctrlKey && (k === 'y' || (k === 'z' && e.shiftKey))) travel(false);
    else if (e.ctrlKey && k === 'z') travel(true);
    else if (k === 'delete' || k === 'backspace') clear();
    else if (k === 'escape') { S.sel = null; menu = ''; }
    else return;
    e.preventDefault();
  }
</script>

<svelte:window onkeydown={keys}
  onpointerdown={(e) => { if (menu && !(e.target as HTMLElement).closest?.('.back') && !document.querySelector('.menu')?.parentElement?.contains(e.target as Node)) menu = ''; }}
  oncontextmenu={(e) => !(e.target as HTMLElement).matches('input, textarea') && e.preventDefault()}
  ondragover={(e) => e.preventDefault()} ondrop={(e) => e.preventDefault()} />
{#if !S.ready}
  <div class="load">{failed || 'Loading…'}</div>
{:else}
  <div class="app">
    <header>
      <div class="pop">
        <button onclick={() => (menu = menu === 'profile' ? '' : 'profile')}><Icon name="layers" size={16} /><b>{profile().name}</b><Icon name="chevron-down" size={15} /></button>
        {#if menu === 'profile'}
          <div class="menu">
            {#each S.cfg.profiles as p (p.id)}<button class="ghost" class:on={p.id === S.profile} onclick={() => goto(p.id, p.pages[0].id)}><span class="grow">{p.name}</span>{#if p.id === S.profile}<Icon name="check" size={15} />{/if}</button>{/each}
            <hr />
            <label class="field"><span>Name</span><input bind:value={cur.name} /></label>
            <label class="field"><span>Switch to it while these programs are in front</span>
              <input placeholder="photoshop, minecraft*" value={cur.apps.join(', ')} onchange={(e) => (cur.apps = e.currentTarget.value.split(',').map((x) => x.trim()).filter(Boolean))} />
              <select aria-label="Add a running program" value="" onchange={(e) => { const a = e.currentTarget.value; if (a && !cur.apps.includes(a)) cur.apps = [...cur.apps, a]; e.currentTarget.value = ''; }}>
                <option value="">Add a running program…</option>{#each running as r}<option>{r}</option>{/each}</select></label>
            <hr />
            <button class="main" onclick={() => { S.templates = true; menu = ''; }}><Icon name="layout-grid" size={16} /> Ready-made profiles</button>
            <div class="two"><button onclick={() => addProfile()}>New</button><button onclick={() => addProfile(profile())}>Duplicate</button><button onclick={importProfile}>Import</button><button onclick={exportProfile}>Export</button></div>
            {#if S.cfg.profiles.length > 1}<button class="danger" onclick={() => (sure === 'profile' ? removeProfile() : (sure = 'profile'))}>{sure === 'profile' ? 'Click again to delete' : 'Delete profile'}</button>{/if}
          </div>
        {/if}
      </div>
      <button class="icon ghost" title="Undo (Ctrl+Z)" aria-label="Undo" disabled={!hist.undo} onclick={() => travel(true)}><Icon name="undo-2" size={16} /></button>
      <button class="icon ghost" title="Redo (Ctrl+Y)" aria-label="Redo" disabled={!hist.redo} onclick={() => travel(false)}><Icon name="redo-2" size={16} /></button>
      <span class="grow"></span>
      {#if S.update}<button class="main" onclick={() => (S.settings = 'update')}><Icon name="download" size={16} /> Update to {S.update.version}</button>{/if}
      <button class:lit={S.board} aria-pressed={S.board} onclick={() => (S.board = !S.board)}><Icon name="megaphone" size={16} /> Soundboard</button>
      <button class="ghost state" class:good={!!S.device} onclick={() => (S.settings = 'test')}><i class:off={S.asleep}></i>{S.device?.name ?? 'No deck connected'}{S.device && S.asleep ? ' (off)' : ''}</button>
      <button class="icon" class:lit={S.asleep} disabled={!S.device} aria-pressed={S.asleep} aria-label={S.asleep ? 'Turn the deck on' : 'Turn the deck off'} title={S.asleep ? 'Turn the deck on' : 'Turn the deck off. Any key on it turns it on again.'} onclick={() => call('sleep_deck', { off: !S.asleep })}><Icon name="power" size={16} /></button>
      <button onclick={() => (S.settings = 'general')}><Icon name="settings" size={16} /> Settings</button>
    </header>
    {#if S.board}<main><Soundboard /></main>{:else}<main>
      <Library />
      <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
      <div class="stage" onclick={(e) => { if (e.target === e.currentTarget) { S.sel = null; menu = ''; } }}>
        {#if S.needsSetup && S.linux && !S.cfg.settings.onboarded || S.deviceError}
          <div class="banner"><Icon name="shield-exclamation-point" /><span class="grow">{S.deviceError || 'Linux needs your permission once, so the deck can press shortcuts.'}</span>
            {#if S.linux}<button class="main" onclick={async () => (S.needsSetup = (await call<boolean>('setup_access')) ?? S.needsSetup)}>Set up access</button>{/if}
            {#if !S.deviceError}<button class="ghost icon" aria-label="Hide" onclick={() => (S.cfg.settings.onboarded = true)}><Icon name="x" size={16} /></button>{/if}</div>
        {/if}
        <div class="pages">
          {#if trail.length}<button class="ghost" onclick={() => goto(S.profile, trail[0].parent!)}><Icon name="house" size={16} /></button>
            {#each trail.slice(0, -1) as t}<Icon name="chevron-right" size={14} /><button class="ghost" onclick={() => goto(S.profile, t.id)}>{t.name}</button>{/each}<Icon name="chevron-right" size={14} />{/if}
          {#each level as p (p.id)}<button class:on={p.id === S.page} class="ghost" onclick={() => goto(S.profile, p.id)}>{#if p.parent}<Icon name="folder" size={15} />{/if}{p.name}</button>{/each}
          <button class="ghost icon" title="Add a page" aria-label="Add a page" onclick={addPage}><Icon name="plus" size={16} /></button>
          <div class="pop">
            <button class="ghost icon" title="Page settings" aria-label="Page settings" onclick={() => (menu = menu === 'page' ? '' : 'page')}><Icon name="ellipsis" size={16} /></button>
            {#if menu === 'page'}<div class="menu right tall">
              <label class="field"><span>Page name</span><input bind:value={now.name} /></label>
              <div class="field"><span>Pictures and videos behind the keys</span><Backgrounds /></div>
              {#if page().parent || profile().pages.filter((p) => !p.parent).length > 1}<button class="danger" onclick={() => (sure === 'page' ? removePage() : (sure = 'page'))}>{sure === 'page' ? 'Click again to delete' : page().parent ? 'Delete folder' : 'Delete page'}</button>{/if}
            </div>{/if}
          </div>
        </div>
        <Deck />
        <p class="dim small">Drag to swap keys or drop pictures on them. Double-click to try a key, scroll on a knob.</p>
      </div>
      <Inspector />
    </main>{/if}
  </div>
  {#if S.settings}<Settings />{/if}
  {#if S.templates}<Templates />{/if}
  {#if S.crop}{#key S.crop}<Crop />{/key}{/if}
  {#if S.making}
    <div class="making"><div role="dialog" aria-label={S.making.title ?? 'Reading the video'}>
      {#if S.making.video}<span class="film" {@attach (n: HTMLElement) => { const v = S.making?.video; if (v) n.replaceChildren(v); }}></span>{/if}
      <b>{S.making.title ?? 'Reading your video…'}</b>
      <progress max={S.making.all || 60} value={S.making.at || undefined}></progress>
      <span class="dim small">This happens only once. {S.making.video ? 'Long videos take a while. Keep this window open.' : ''}</span>
      {#if S.making.cancel}<button onclick={S.making.cancel}>Cancel</button>{/if}
    </div></div>
  {/if}
  <div class="toasts" role="status">{#each S.toasts as t (t.id)}<div class:good={t.good}><Icon name={t.good ? 'circle-check' : 'circle-exclamation-point'} size={17} />{t.text}</div>{/each}</div>
{/if}

<style>
  .lit { border-color: var(--blue); }
  .load { height: 100%; display: grid; place-items: center; }
  .app { height: 100%; display: flex; flex-direction: column; }
  header { display: flex; align-items: center; gap: 8px; padding: 9px 12px; background: var(--side); border-bottom: 1px solid var(--line); }
  main { flex: 1; display: flex; min-height: 0; }
  .stage { flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 16px; padding: 18px; }
  .pages { display: flex; align-items: center; justify-content: center; gap: 3px; flex-wrap: wrap; }
  .pages .on { background: var(--card); border-color: var(--line); font-weight: 600; }
  .pop { position: relative; }
  .menu { position: absolute; top: calc(100% + 6px); left: 0; z-index: 10; width: 280px; background: var(--side); border: 1px solid var(--line); border-radius: 12px; padding: 12px; display: flex; flex-direction: column; gap: 10px; box-shadow: 0 12px 34px rgb(0 0 0 / 0.35); }
  .menu.right { left: auto; right: -130px; }
  .menu > .ghost { justify-content: flex-start; text-align: left; margin-bottom: -7px; }
  .menu .on { background: var(--hover); }
  .two { display: grid; grid-template-columns: 1fr 1fr; gap: 6px; }
  hr { width: 100%; border: 0; border-top: 1px solid var(--line); margin: 4px 0; }
  .state i { width: 9px; height: 9px; border-radius: 50%; background: var(--red); }
  .state.good i.off { background: var(--dim); }
  .state.good i:not(.off) { background: var(--green); }
  .banner { display: flex; align-items: center; gap: 12px; background: color-mix(in srgb, var(--yellow) 16%, transparent); border-radius: 12px; padding: 10px 14px; width: min(100%, 640px); }
  .tall { max-height: calc(100vh - 210px); overflow-y: auto; }
  .making { position: fixed; inset: 0; z-index: 30; display: grid; place-items: center; background: rgb(0 0 0 / 0.55); }
  .making > div { display: flex; flex-direction: column; gap: 10px; width: 340px; padding: 18px; background: var(--side); border: 1px solid var(--line); border-radius: 14px; }
  .film :global(video) { width: 100%; aspect-ratio: 5 / 3; object-fit: cover; border-radius: 8px; background: #000; }
  progress { width: 100%; }
  .toasts { position: fixed; bottom: 18px; left: 50%; transform: translateX(-50%); display: flex; flex-direction: column; gap: 8px; z-index: 40; pointer-events: none; }
  .toasts div { display: flex; gap: 9px; align-items: center; background: #7d2733; color: #fff; border-radius: 10px; padding: 10px 14px; max-width: 520px; box-shadow: 0 8px 24px rgb(0 0 0 / 0.35); }
  .toasts .good { background: #1c5c3c; }
</style>
