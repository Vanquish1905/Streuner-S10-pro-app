import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export type Action = { kind: string; p?: Record<string, any> };
export type Tile = {
  title: string; title_pos: string; title_size: number; title_color: string; bg: string; icon: string;
  icon_auto: boolean; icon_on: string; icon_color: string; icon_scale: number; press: Action; hold: Action;
};
export type Dial = { left: Action; right: Action; press: Action };
export type Page = {
  id: string; name: string; parent: string | null; keys: (Tile | null)[]; strip: (Tile | null)[]; dials: Dial[]; wallpaper: string;
};
export type Profile = { id: string; name: string; apps: string[]; pages: Page[] };
export type Config = { settings: Record<string, any>; profiles: Profile[]; active_profile: string };
export type FieldDef = {
  k: string; label: string; type: string; default?: any; options?: [string, string][]; help?: string; min?: number; max?: number;
};
export type Kind = {
  kind: string; name: string; icon: string; icon_on?: string; desc?: string; fields: FieldDef[]; dial?: boolean; step_only?: boolean;
};
export type Category = { name: string; icon: string; actions: Kind[] };
export type Sel = { type: 'key' | 'strip' | 'dial'; i: number };
type Discord = { connected: boolean; user: string; error: string };
type Obs = { connected: boolean; error: string; scenes: string[]; inputs: Record<string, boolean> };
export type Update = { version: string; notes: string; size: number };

export const S = $state({
  ready: false,
  cfg: null as unknown as Config,
  catalog: [] as Category[],
  profile: '',
  page: '',
  tiles: Array(14).fill('') as string[],
  sel: null as Sel | null,
  device: null as null | { name: string; serial: string; firmware: string; id: string },
  deviceError: '',
  services: { discord: {} as Discord, obs: {} as Obs },
  secrets: {} as Record<string, boolean>,
  autostart: false,
  needsSetup: false,
  linux: false,
  version: '',
  redirect: '',
  update: null as Update | null,
  progress: -1,
  toasts: [] as { id: number; text: string; good: boolean }[],
  clip: null as { type: 'tile' | 'dial'; data: any } | null,
  settings: '' as string,
  pressed: '' as string,
  inputs: [] as string[],
  drag: null as null | { kind?: string; from?: Sel },
});

class Icons { all = $state.raw<Record<string, [string, string]>>({}); }
export const icons = new Icons();

export const kinds = () => S.catalog.flatMap((c) => c.actions);
export const kindOf = (a?: Action | null) => (a?.kind ? kinds().find((k) => k.kind === a.kind) : undefined);
export const profile = () => S.cfg.profiles.find((p) => p.id === S.profile) ?? S.cfg.profiles[0];
export const page = () => profile().pages.find((p) => p.id === S.page) ?? profile().pages[0];
export const uid = () => Math.random().toString(36).slice(2, 9);
export const clone = <T>(x: T): T => JSON.parse(JSON.stringify(x));

export function newAction(kind: string): Action {
  const p: Record<string, any> = {};
  for (const f of kinds().find((k) => k.kind === kind)?.fields ?? []) if (f.default !== undefined) p[f.k] = f.default;
  return { kind, p };
}
export const newTile = (kind = ''): Tile => ({
  title: '', title_pos: 'bottom', title_size: 16, title_color: '#ffffff', bg: '#16181d', icon: '', icon_auto: false,
  icon_on: '', icon_color: '', icon_scale: 100, press: kind ? newAction(kind) : { kind: '' }, hold: { kind: '' },
});
export const newPage = (name: string, parent: string | null = null): Page => ({
  id: uid(), name, parent, keys: Array(10).fill(null), strip: Array(4).fill(null),
  dials: Array.from({ length: 4 }, () => ({ left: { kind: '' }, right: { kind: '' }, press: { kind: '' } })), wallpaper: '',
});

let n = 0;
export function toast(text: string, good = false) {
  if (S.toasts.some((t) => t.text === text)) return;
  const id = ++n;
  S.toasts.push({ id, text, good });
  setTimeout(() => (S.toasts = S.toasts.filter((t) => t.id !== id)), good ? 3000 : 6000);
}

/** Calls the app; problems become a message instead of an exception. */
export async function call<T = any>(cmd: string, args?: Record<string, any>): Promise<T | undefined> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    toast(String(e));
  }
}

// ---- saving and undo

let last = '';
let timer: ReturnType<typeof setTimeout> | undefined;
let undo: string[] = [];
let redo: string[] = [];
export const hist = $state({ undo: false, redo: false });
const flags = () => { hist.undo = undo.length > 0; hist.redo = redo.length > 0; };

/** Called whenever the configuration may have changed. */
export function changed(json: string) {
  if (!last || json === last) return void (last ||= json);
  clearTimeout(timer);
  timer = setTimeout(() => {
    undo = [...undo.slice(-60), last];
    redo = [];
    last = json;
    flags();
    call('save_config', { config: JSON.parse(json) });
  }, 220);
}
export function travel(back: boolean) {
  const from = back ? undo : redo;
  const json = from.pop();
  if (!json) return;
  (back ? redo : undo).push(last);
  last = json;
  S.cfg = JSON.parse(json);
  flags();
  call('save_config', { config: S.cfg });
}

export function goto(prof: string, pg: string) {
  S.profile = prof;
  S.page = pg;
  S.sel = null;
  // Make sure the engine already knows a page that was just created.
  setTimeout(() => call('goto_page', { profile: prof, page: pg }), 260);
  call('goto_page', { profile: prof, page: pg });
}

// ---- editing

export function tileAt(s: Sel) {
  return s.type === 'key' ? page().keys[s.i] : s.type === 'strip' ? page().strip[s.i] : null;
}
export function setTile(s: Sel, t: Tile | null) {
  if (s.type === 'key') page().keys[s.i] = t;
  else if (s.type === 'strip') page().strip[s.i] = t;
}

const PAIRS: Record<string, [string, string, string]> = {
  vol: ['vol.down', 'vol.up', 'vol.mute'], mic: ['mic.down', 'mic.up', 'mic.mute'],
};
export function dialFor(kind: string): Dial {
  const none = { kind: '' };
  const pair = PAIRS[kind.split('.')[0]];
  if (pair) return { left: newAction(pair[0]), right: newAction(pair[1]), press: newAction(pair[2]) };
  const dir = (a: string, b: string) => {
    const make = (m: string) => { const x = newAction(kind); x.p![a] = m; return x; };
    return { left: make(b.split('|')[0]), right: make(b.split('|')[1]) };
  };
  if (kind === 'mouse.scroll') return { ...dir('dir', 'up|down'), press: { kind: 'mouse.click', p: { button: 'middle' } } };
  if (kind.startsWith('page.')) return { left: newAction('page.prev'), right: newAction('page.next'), press: newAction('page.first') };
  if (kind === 'deck.brightness') return { ...dir('mode', 'down|up'), press: newAction('deck.sleep') };
  if (kind === 'discord.input') return { ...dir('mode', 'down|up'), press: newAction('discord.mute') };
  if (kind === 'discord.output') return { ...dir('mode', 'down|up'), press: newAction('discord.deafen') };
  if (kind === 'vol.app') return { ...dir('mode', 'down|up'), press: (() => { const x = newAction(kind); x.p!.mode = 'mute'; return x; })() };
  if (kind.startsWith('media.')) return { left: newAction('media.prev'), right: newAction('media.next'), press: newAction('media.play') };
  return { left: none, right: none, press: newAction(kind) };
}

/** Puts an action from the library on a control. */
export function place(kind: string, s: Sel) {
  if (s.type === 'dial') {
    page().dials[s.i] = dialFor(kind);
  } else {
    const old = tileAt(s);
    const t = newTile(kind);
    if (old) Object.assign(t, { bg: old.bg, title_color: old.title_color, title_size: old.title_size, title_pos: old.title_pos });
    if (kind === 'folder.enter') {
      const f = newPage('New folder', page().id);
      f.keys[0] = newTile('folder.back');
      profile().pages.push(f);
      t.press.p = { page: f.id };
      t.title = 'New folder';
    }
    setTile(s, t);
  }
  S.sel = s;
}

export function move(from: Sel, to: Sel) {
  if (from.type === 'dial' || to.type === 'dial') {
    if (from.type !== 'dial' || to.type !== 'dial') return;
    const d = page().dials;
    [d[from.i], d[to.i]] = [d[to.i], d[from.i]];
  } else {
    const [a, b] = [clone(tileAt(from)), clone(tileAt(to))];
    setTile(to, a);
    setTile(from, b);
  }
  S.sel = to;
}

export function copy() {
  if (!S.sel) return;
  const d = S.sel.type === 'dial' ? page().dials[S.sel.i] : tileAt(S.sel);
  if (d) {
    S.clip = { type: S.sel.type === 'dial' ? 'dial' : 'tile', data: clone(d) };
    toast('Copied', true);
  }
}
export function paste() {
  if (!S.sel || !S.clip || (S.sel.type === 'dial') !== (S.clip.type === 'dial')) return;
  if (S.sel.type === 'dial') page().dials[S.sel.i] = clone(S.clip.data);
  else setTile(S.sel, clone(S.clip.data));
}
export function clear(s = S.sel) {
  if (!s) return;
  if (s.type === 'dial') page().dials[s.i] = { left: { kind: '' }, right: { kind: '' }, press: { kind: '' } };
  else setTile(s, null);
}

/** Uses the program's own icon and name for a key, unless the user chose something else. */
export async function applyApp(t: Tile, app: { id: string; name: string }, oldName: string) {
  if (!t.title || t.title === oldName) t.title = app.name;
  if (t.icon && !t.icon_auto) return;
  try {
    const icon = await invoke<string>('use_app_icon', { id: app.id });
    Object.assign(t, { icon, icon_auto: true });
  } catch {
    Object.assign(t, { icon: '', icon_auto: false }); // the general app symbol is fine
  }
}
export async function applyFavicon(t: Tile, url: string) {
  if (!url.trim() || (t.icon && !t.icon_auto)) return;
  try {
    const icon = await invoke<string>('use_favicon', { url });
    if (!t.icon || t.icon_auto) Object.assign(t, { icon, icon_auto: true });
  } catch (e) {
    toast(String(e));
  }
}

export async function toBase64(f: Blob): Promise<string> {
  return new Promise((ok, no) => {
    const r = new FileReader();
    r.onload = () => ok(r.result as string);
    r.onerror = () => no(r.error);
    r.readAsDataURL(f);
  });
}

const inputText = (e: any) =>
  e.t === 'key' ? `Key ${e.i + 1} ${e.down ? 'pressed' : 'released'}`
  : e.t === 'turn' ? `Knob ${e.i + 1} turned ${e.dir > 0 ? 'right' : 'left'}`
  : e.t === 'push' ? `Knob ${e.i + 1} ${e.down ? 'pressed' : 'released'}`
  : e.t === 'touch' ? `Touch strip ${e.i + 1} tapped`
  : `Swiped ${e.right ? 'right' : 'left'}`;

export async function boot() {
  const on = <T>(name: string, f: (v: T) => void) => listen<T>(name, (e) => f(e.payload));
  await Promise.all([
    on<{ i: number; src: string }>('tile', (t) => (S.tiles[t.i] = t.src)),
    on<any>('device', (d) => (S.device = d)),
    on<string>('device_error', (e) => (S.deviceError = e)),
    on<{ profile: string; page: string }>('position', (p) => {
      if (!S.cfg?.profiles.find((x) => x.id === p.profile)?.pages.some((x) => x.id === p.page)) return;
      if (p.profile !== S.profile || p.page !== S.page) S.sel = null;
      S.profile = p.profile;
      S.page = p.page;
    }),
    on<any>('services', (s) => (S.services = s)),
    on<string>('toast', (t) => toast(t)),
    on<Update>('update', (u) => (S.update = u)),
    on<number>('update_progress', (p) => (S.progress = p)),
    on<any>('input', (e) => {
      S.inputs = [inputText(e), ...S.inputs].slice(0, 8);
      const id = e.t === 'key' ? `key${e.i}` : e.t === 'touch' ? `strip${e.i}` : e.t === 'swipe' ? '' : `dial${e.i}`;
      S.pressed = e.down === false ? '' : id;
      if (e.down === undefined) setTimeout(() => (S.pressed = ''), 160);
    }),
    on<string>('raw', (r) => (S.inputs = [`Unknown signal: ${r}`, ...S.inputs].slice(0, 8))),
  ]);
  const s = await invoke<any>('start');
  S.cfg = s.config;
  S.catalog = s.catalog;
  S.profile = s.config.active_profile;
  S.page ||= profile().pages[0].id;
  Object.assign(S, {
    services: s.services, secrets: s.secrets, autostart: s.autostart, needsSetup: s.needs_setup, linux: s.linux,
    version: s.version, update: s.update, deviceError: s.device_error, redirect: s.redirect, ready: true,
  });
  icons.all = JSON.parse(await invoke<string>('icon_library'));
}

/** For search fields that should be ready to type in. */
export const focus = (el: HTMLElement) => el.focus();
