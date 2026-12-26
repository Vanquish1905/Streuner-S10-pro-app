<script lang="ts">
  import { S, call, toast, type Update } from '../state.svelte';
  import Icon from './Icon.svelte';
  import PictureField from './PictureField.svelte';
  const s = $derived(S.cfg.settings);
  const TABS = [['general', 'General', 'settings'], ['device', 'Deck & light', 'sun'], ['screens', 'Pictures', 'image'], ['discord', 'Discord', 'brand:discord'], ['obs', 'OBS Studio', 'brand:obsstudio'], ['ha', 'Home Assistant', 'brand:homeassistant'], ['update', 'Updates', 'download'], ['test', 'Test the deck', 'activity']];
  const MODES = [['none', 'Keep showing my keys'], ['picture', 'A picture'], ['clock', 'A clock'], ['off', 'Turn the display off']];
  let secret = $state<Record<string, string>>({});
  let busy = $state('');
  let checked = $state(false);
  let armed = $state(false);

  async function save(name: string) {
    await call('set_secret', { name, value: secret[name] ?? '' });
    S.secrets[name] = !!secret[name]?.trim();
    secret[name] = '';
  }
  async function connect() {
    busy = 'discord';
    if (secret.discord_client_secret) await save('discord_client_secret');
    s.discord_enabled = true;
    // Wait until the settings are stored, then ask Discord.
    setTimeout(async () => { await call('discord_connect'); busy = ''; }, 500);
  }
  async function writeBoot() {
    busy = 'boot';
    const name = bootPic;
    try {
      const { invoke } = await import('@tauri-apps/api/core');
      await invoke('set_boot_picture', { name });
      s.boot_picture = name;
      toast('Startup picture saved on the deck', true);
    } catch (e) { toast(String(e)); }
    busy = '';
    armed = false;
  }
  let found = $state<number | null>(null);
  async function tryHa() {
    busy = 'ha';
    if (secret.ha_token) await save('ha_token');
    // Wait until the address is stored.
    await new Promise((r) => setTimeout(r, 400));
    found = (await call<unknown[]>('ha_entities'))?.length ?? null;
    busy = '';
  }
  let bootPic = $state(S.cfg.settings.boot_picture);
  async function check() {
    busy = 'update';
    const u = await call<Update | null>('check_update');
    S.update = u ?? null;
    checked = u === null;
    busy = '';
  }
  async function install() {
    busy = 'install';
    S.progress = 0;
    await call('install_update');
    busy = '';
    S.progress = -1;
  }
</script>

{#snippet toggle(k: string, label: string, help = '')}
  <label class="line"><span class="grow">{label}{#if help}<small class="dim">{help}</small>{/if}</span><input type="checkbox" bind:checked={s[k]} /></label>
{/snippet}
{#snippet hidden(name: string, label: string)}
  <label class="field"><span>{label}</span><div class="row"><input type="password" autocomplete="off" placeholder={S.secrets[name] ? 'Saved' : ''} bind:value={secret[name]} />
    <button onclick={() => save(name)} disabled={!secret[name] && !S.secrets[name]}>{secret[name] || !S.secrets[name] ? 'Save' : 'Remove'}</button></div></label>
{/snippet}

<svelte:window onkeydown={(e) => e.key === 'Escape' && (S.settings = '')} />
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="back" onclick={(e) => e.target === e.currentTarget && (S.settings = '')}>
  <div class="modal" role="dialog" aria-label="Settings">
    <header><h2 class="grow">Settings</h2><button class="icon ghost" aria-label="Close" onclick={() => (S.settings = '')}><Icon name="x" /></button></header>
    <div class="split">
      <nav>{#each TABS as [id, n, ic]}<button class="ghost" class:on={S.settings === id} onclick={() => (S.settings = id)}><Icon name={ic} size={16} />{n}</button>{/each}</nav>
      <div class="scroll body">
        {#if S.settings === 'general'}
          <label class="line"><span class="grow">Start with my PC<small class="dim">Starts quietly in the background, without a window.</small></span>
            <input type="checkbox" checked={S.autostart} onchange={async (e) => (S.autostart = (await call<boolean>('set_autostart', { on: e.currentTarget.checked })) ?? S.autostart)} /></label>
          <label class="line"><span class="grow">Theme</span><select bind:value={s.theme}><option value="dark">Dark</option><option value="light">Light</option></select></label>
          {@render toggle('auto_profile', 'Switch profiles automatically', S.linux ? 'Uses the programs you set for each profile. On Linux this works on X11, not on Wayland.' : 'Uses the programs you set for each profile.')}
          {#if S.linux && S.needsSetup}
            <div class="note"><b>Keyboard access is missing</b><p>Linux needs your permission once so the deck can press shortcuts for you.</p>
              <button class="main" onclick={async () => (S.needsSetup = (await call<boolean>('setup_access')) ?? S.needsSetup)}>Set up access</button></div>
          {/if}
        {:else if S.settings === 'device'}
          <label class="field"><span>Brightness: {s.brightness}%</span><input type="range" min="1" max="100" bind:value={s.brightness} /></label>
          {@render toggle('led_on', 'Knob lights', 'Only on decks that have them.')}
          {#if s.led_on}<label class="line"><span class="grow">Light color</span><input type="color" bind:value={s.led_color} /></label>{/if}
          {@render toggle('knob_display', 'Show what a knob does while I turn it', 'On the touch strip, right above the knob.')}
          {@render toggle('swipe_pages', 'Swipe on the touch strip to change pages')}
          {#if s.swipe_pages}{@render toggle('swipe_invert', 'Reverse the swipe direction')}{/if}
          {@render toggle('lock_input', 'Ignore the deck while my PC is locked', 'Recommended, so nobody can use your keys.')}
        {:else if S.settings === 'screens'}
          <section><h3>While my PC is locked</h3>
            <select bind:value={s.lock.mode}>{#each [...MODES, ['boot', "The deck's startup picture"]] as [v, l]}<option value={v}>{l}</option>{/each}</select>
            {#if s.lock.mode === 'picture'}<PictureField value={s.lock.picture} onset={(v) => (s.lock.picture = v)} />{/if}</section>
          <section><h3>When I don't use the deck</h3>
            <div class="row"><select bind:value={s.idle.mode}>{#each MODES as [v, l]}<option value={v}>{l}</option>{/each}</select>
              {#if s.idle.mode !== 'none'}<span class="dim">after</span><input class="num" type="number" min="1" max="600" bind:value={s.idle_minutes} /><span class="dim">minutes</span>{/if}</div>
            {#if s.idle.mode === 'picture'}<PictureField value={s.idle.picture} onset={(v) => (s.idle.picture = v)} />{/if}</section>
          <section><h3>Startup picture</h3>
            <p class="dim small">Shown while the PC boots and whenever this app isn't running. It is stored inside the deck.</p>
            <PictureField value={bootPic} onset={(v) => { bootPic = v; armed = false; }} />
            {#if bootPic}
              {#if !armed}<button onclick={() => (armed = true)} disabled={!S.device}>Save to the deck</button>
              {:else}<div class="note"><b>This writes to the deck's permanent memory.</b>
                <p>The picture is converted to the exact format this deck family uses. The manufacturer still warns that a failed write can damage a deck, so don't unplug it, and don't do this often.</p>
                <div class="row"><button class="main" onclick={writeBoot} disabled={busy === 'boot'}>{busy === 'boot' ? 'Writing, please wait…' : 'Write picture'}</button><button onclick={() => (armed = false)} disabled={busy === 'boot'}>Cancel</button></div></div>{/if}
            {/if}</section>
          <section>
            {@render toggle('seamless', 'Seamless pictures (experimental)', 'Fills the gaps between the keys for the lock and idle pictures. Not every deck supports it, so try it first.')}
            <button onclick={() => call('test_seamless')} disabled={!S.device}>Show a test picture for 4 seconds</button>
            <p class="dim small">If you see one smooth colour gradient, turn it on. If the deck stays black, leave it off.</p></section>
        {:else if S.settings === 'discord'}
          {#if S.services.discord.connected}<p class="ok"><Icon name="circle-check" size={17} /> Connected as {S.services.discord.user}</p>
          {:else if s.discord_enabled && S.services.discord.error}<p class="note">{S.services.discord.error}</p>{/if}
          <p>Mute, deafen and volume then work even when Discord is in the background, and the keys always show the real state. Discord asks you to create a free personal "application" for this once:</p>
          <ol><li>Open <button class="link" onclick={() => call('open_link')}>discord.com/developers/applications</button> and click <b>New Application</b>. Any name works.</li>
            <li>Go to <b>OAuth2</b>, add <code>{S.redirect}</code> under Redirects and save.</li>
            <li>Copy the <b>Client ID</b> and <b>Client Secret</b> into the fields below.</li>
            <li>Click Connect and allow it in the Discord window that opens.</li></ol>
          <label class="field"><span>Client ID</span><input bind:value={s.discord_client_id} /></label>
          <label class="field"><span>Client Secret</span><input type="password" autocomplete="off" placeholder={S.secrets.discord_client_secret ? 'Saved' : ''} bind:value={secret.discord_client_secret} /></label>
          <div class="row"><button class="main" onclick={connect} disabled={!s.discord_client_id || (!secret.discord_client_secret && !S.secrets.discord_client_secret) || busy === 'discord'}>Connect</button>
            {#if s.discord_enabled}<button onclick={() => (s.discord_enabled = false)}>Turn off</button>{/if}</div>
          <p class="dim small">Without this, Discord keys can press a backup shortcut that you also set in Discord under Settings &gt; Keybinds.</p>
        {:else if S.settings === 'obs'}
          {#if S.services.obs.connected}<p class="ok"><Icon name="circle-check" size={17} /> Connected</p>
          {:else if s.obs_enabled && S.services.obs.error}<p class="note">{S.services.obs.error}</p>{/if}
          <p>In OBS, open <b>Tools &gt; WebSocket Server Settings</b>, turn the server on and copy the password from <b>Show Connect Info</b>.</p>
          {@render toggle('obs_enabled', 'Connect to OBS')}
          {@render hidden('obs_password', 'Password')}
          <div class="row"><label class="field grow"><span>Address</span><input bind:value={s.obs_host} /></label><label class="field"><span>Port</span><input class="num" type="number" bind:value={s.obs_port} /></label></div>
        {:else if S.settings === 'ha'}
          <p>Switch lights, start scenes, change the heating and show sensors on your deck.</p>
          <ol><li>Open Home Assistant, click your name at the bottom left and choose <b>Security</b>.</li>
            <li>Under <b>Long-lived access tokens</b>, click <b>Create token</b>, give it any name and copy it.</li>
            <li>Paste it below. The address is the one you see in your browser.</li></ol>
          <label class="field"><span>Address</span><input placeholder="homeassistant.local:8123" bind:value={s.ha_url} /></label>
          {@render hidden('ha_token', 'Token')}
          <div class="row"><button class="main" onclick={tryHa} disabled={!s.ha_url || (!secret.ha_token && !S.secrets.ha_token) || busy === 'ha'}>{busy === 'ha' ? 'Connecting…' : 'Connect'}</button>
            {#if found !== null}<span class="ok"><Icon name="circle-check" size={17} /> Connected, {found} devices and values found</span>{/if}</div>
          <p class="dim small">The token stays on this PC and is only sent to this address. Use https if you reach Home Assistant over the internet.</p>
        {:else if S.settings === 'update'}
          <p>You have version <b>{S.version}</b>.</p>
          {#if S.update}
            <div class="note"><b>Version {S.update.version} is available</b>{#if S.update.notes}<pre>{S.update.notes}</pre>{/if}
              <button class="main" onclick={install} disabled={!!busy}>{busy === 'install' ? (S.progress < 100 ? `Downloading ${Math.max(0, S.progress)}%` : 'Installing…') : 'Update now'}</button></div>
          {:else}<div class="row"><button onclick={check} disabled={!!busy}>{busy === 'update' ? 'Checking…' : 'Check for updates'}</button>{#if checked}<span class="ok">You're up to date</span>{/if}</div>{/if}
          {@render toggle('auto_update', 'Check for updates automatically')}
          <p class="dim small">Updates replace the installed version completely. Your keys and settings stay.</p>
          <p class="dim small">S10 Studio is made by Vanquish1905 together with Claude.</p>
          <details><summary>Private repository</summary><div class="col top"><p class="dim small">Only needed while the GitHub project is private: a fine-grained token with read access to its contents.</p>{@render hidden('github_token', 'GitHub token')}</div></details>
        {:else if S.settings === 'test'}
          <p>{#if S.device}<b>{S.device.name}</b> <span class="dim">{S.device.id} {S.device.firmware}</span>{:else}No deck connected.{/if}</p>
          <p class="dim">Press keys, turn knobs and swipe on the deck. Everything it reports appears here.</p>
          <div class="log">{#each S.inputs as x}<div>{x}</div>{:else}<div class="dim">Waiting for input…</div>{/each}</div>
        {/if}
      </div>
    </div>
  </div>
</div>

<style>
  .split { display: flex; flex: 1; min-height: 0; }
  nav { width: 194px; flex: none; padding: 10px; border-right: 1px solid var(--line); display: flex; flex-direction: column; gap: 2px; }
  nav button { justify-content: flex-start; white-space: nowrap; }
  nav .on { background: var(--hover); font-weight: 600; }
  .body { flex: 1; padding: 18px 20px; display: flex; flex-direction: column; gap: 16px; }
  .body > * { flex: none; }
  section { display: flex; flex-direction: column; gap: 10px; align-items: flex-start; padding-bottom: 16px; border-bottom: 1px solid var(--line); }
  section:last-child { border: 0; }
  .line { display: flex; gap: 14px; align-items: center; width: 100%; }
  .line small { display: block; font-size: 12.5px; }
  .line input[type='checkbox'] { width: 18px; height: 18px; flex: none; }
  .line select { width: 130px; }
  .num { width: 84px !important; }
  .note { background: color-mix(in srgb, var(--yellow) 15%, transparent); border-radius: 10px; padding: 12px; display: flex; flex-direction: column; gap: 8px; align-items: flex-start; }
  .ok { color: var(--green); display: flex; gap: 6px; align-items: center; }
  ol { margin: 0; padding-left: 20px; display: flex; flex-direction: column; gap: 6px; }
  code { background: var(--bg); padding: 1px 6px; border-radius: 5px; user-select: text; -webkit-user-select: text; }
  pre { white-space: pre-wrap; margin: 0; font: inherit; }
  .log { background: var(--bg); border-radius: 10px; padding: 12px; min-height: 200px; }
  .top { padding-top: 10px; }
  summary { cursor: pointer; }
</style>
