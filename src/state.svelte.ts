import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export type Action = { kind: string; p?: Record<string, any> };
export type Tile = {
  title: string; title_pos: string; title_size: number; title_color: string; bg: string; icon: string;
  icon_auto: boolean; icon_on: string; icon_color: string; icon_scale: number; press: Action; hold: Action;
};
export type Turn = { name: string; left: Action; right: Action };
export type Dial = Turn & { press: Action; hold?: Action; push_left?: Action; push_right?: Action; speed: number; accel: boolean; more?: Turn[] };
export type KnobPreset = Turn & { group: string; icon: string; press: Action; accel?: boolean; push_left?: Action; push_right?: Action };
export type ProfilePreset = { name: string; icon: string; desc: string; apps: string[]; keys: Partial<Tile>[]; strip: Partial<Tile>[]; dials: string[] };
export type Page = {
  id: string; name: string; parent: string | null; keys: (Tile | null)[]; strip: (Tile | null)[]; dials: Dial[]; wallpaper: string; wallpapers: string[];
};
export type Profile = { id: string; name: string; apps: string[]; pages: Page[] };
export type Sound = { file: string; name: string; icon: string; volume: number; start: number; end: number; secs: number };
export type Config = { settings: Record<string, any>; profiles: Profile[]; active_profile: string; sounds: Sound[]; sound_favs: string[] };
export type FieldDef = {
  k: string; label: string; type: string; default?: any; options?: [string, string, string?][]; help?: string; min?: number; max?: number;
  /** Only shown while another field has this value, e.g. `mode=tap`. */
  show?: string;
  /** Only exists on this system. */
  os?: 'linux'; lazy?: boolean; domains?: string;
};
export type Kind = {
  kind: string; name: string; icon: string; icon_on?: string; desc?: string; fields: FieldDef[]; os?: 'linux'; dial?: boolean; step_only?: boolean;
  /** What Discord calls this function in its keybind list, and the keys for it. */
  bind?: string; key?: string;
};
export type Category = { name: string; icon: string; actions: Kind[] };
export type Sel = { type: 'key' | 'strip' | 'dial'; i: number };
type Obs = { connected: boolean; error: string; scenes: string[]; inputs: Record<string, boolean> };
export type Update = { version: string; notes: string; size: number };

export const S = $state({
  ready: false,
  cfg: null as unknown as Config,
  catalog: [] as Category[],
  presets: { knobs: [] as KnobPreset[], profiles: [] as ProfilePreset[] },
  profile: '',
  page: '',
  tiles: Array(14).fill('') as string[],
  sel: null as Sel | null,
  device: null as null | { name: string; serial: string; firmware: string; id: string },
  deviceError: '',
  /** The deck was switched off. */
  asleep: false,
  /** The picture that is being moved around, and what to do with its new name. */
  crop: null as null | { value: string; onset: (v: string) => void },
  services: { obs: {} as Obs },
  secrets: {} as Record<string, boolean>,
  autostart: false,
  needsSetup: false,
  linux: false,
  version: '',
  update: null as Update | null,
  progress: -1,
  toasts: [] as { id: number; text: string; good: boolean }[],
  clip: null as { type: 'tile' | 'dial'; data: any } | null,
  settings: '' as string,
  /** The window with ready-made profiles is open. */
  templates: false,
  /** The soundboard is open instead of the deck. */
  board: false,
  /** Ready-made sounds, and which sounds play right now. */
  sounds: [] as { id: string; name: string; group: string; icon: string; secs: number }[],
  playing: [] as string[],
  pressed: '' as string,
  inputs: [] as string[],
  /** What the running website video says, e.g. that it is loading. */
  stream: '',
  /** A video or sound that is being read. */
  making: null as null | { title?: string; at: number; all: number; video?: HTMLVideoElement; cancel?: () => void },
  /** Pictures a second the deck really shows, or -1. */
  videoFps: -1,
  drag: null as null | { kind?: string; p?: Record<string, any>; from?: Sel },
});

class Icons { all = $state.raw<Record<string, [string, string]>>({}); }
export const icons = new Icons();

export const kinds = () => S.catalog.flatMap((c) => c.actions);
export const kindOf = (a?: Action | null) => (a?.kind ? kinds().find((k) => k.kind === a.kind) : undefined);
export const profile = () => S.cfg.profiles.find((p) => p.id === S.profile) ?? S.cfg.profiles[0];
export const page = () => profile().pages.find((p) => p.id === S.page) ?? profile().pages[0];
export const uid = () => Math.random().toString(36).slice(2, 9);
export const clone = <T>(x: T): T => JSON.parse(JSON.stringify(x));

/** Keys that no keyboard has. Linux desktops use some of them, for example to mute the microphone, so those come last. */
export function ownKeys(): string[] {
  const f = Array.from({ length: 12 }, (_, i) => `F${i + 13}`);
  const extra = Array.from({ length: 8 }, (_, i) => `Own${i + 1}`);
  // The keys for Discord also come last, see actions.json.
  const taken = ['F17', 'F18', 'F19', 'F24', ...(S.linux ? ['F13', 'F20', 'F21', 'F22', 'F23'] : [])];
  return [...f.filter((k) => !taken.includes(k)), ...extra, ...taken];
}
/** Own keys of this profile and what they are called. */
export function ownUses(p = profile()): Map<string, string> {
  const m = new Map<string, string>();
  const look = (x: any, title = '') => {
    if (!x || typeof x !== 'object') return;
    if (x.kind === 'game.own' && x.p?.key) m.set(x.p.key, m.get(x.p.key) || x.p.name || title);
    for (const [k, v] of Object.entries(x)) look(v, k === 'press' ? (x.title ?? '') : k === 'hold' ? '' : title);
  };
  look(p.pages);
  return m;
}
const freeKey = (p?: Profile) => { const used = ownUses(p); return ownKeys().find((k) => !used.has(k)) ?? ''; };

export function newAction(kind: string): Action {
  const p: Record<string, any> = {};
  for (const f of kinds().find((k) => k.kind === kind)?.fields ?? []) {
    if (f.default !== undefined) p[f.k] = f.default;
    if (f.type === 'own_key') p[f.k] = freeKey();
  }
  return { kind, p };
}
/** A chosen command of a program gives the key its symbol, unless the user set their own. New keys have no title. */
export function dress(t: Tile, old?: Action) {
  const sound = (f?: string): [string, string, string?] | undefined => {
    const [own, s] = [S.cfg.sounds.find((x) => x.file === f), S.sounds.find((x) => `s10:${x.id}` === f)];
    return own ? [own.file, own.name, own.icon] : s && [s.id, s.name, s.icon];
  };
  const find = (a?: Action) => (a?.kind === 'sound.play' ? sound(a.p?.path) : a?.kind.startsWith('pack.') ? kindOf(a)?.fields[0].options?.find((o) => o[0] === a.p?.cmd) : undefined);
  const [was, is] = [find(old), find(t.press)];
  if (t.title && t.title === was?.[1]) t.title = is?.[1] ?? '';
  if (!t.icon || t.icon_auto) {
    const i = is?.[2];
    if (is || was) Object.assign(t, { icon: i ? (i.includes(':') ? i : `lucide:${i}`) : '', icon_auto: !!i });
  }
}
export const newDial = (d: Partial<Dial> = {}): Dial => ({
  name: '', left: { kind: '' }, right: { kind: '' }, press: { kind: '' }, speed: 1, accel: false, ...clone(d),
});
export const newTile = (kind = ''): Tile => ({
  title: '', title_pos: 'bottom', title_size: 16, title_color: '#ffffff', bg: '#16181d', icon: '', icon_auto: false,
  icon_on: '', icon_color: '', icon_scale: 100, press: kind ? newAction(kind) : { kind: '' }, hold: { kind: '' },
});
export const newPage = (name: string, parent: string | null = null): Page => ({
  id: uid(), name, parent, keys: Array(10).fill(null), strip: Array(4).fill(null),
  dials: Array.from({ length: 4 }, () => newDial()), wallpaper: '', wallpapers: [],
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

export const presetDial = ({ name, left, right, press, accel, push_left, push_right }: KnobPreset) =>
  newDial({ name, left, right, press, accel: !!accel, ...(push_left && { push_left }), ...(push_right && { push_right }) });

/** The knob setup that fits an action from the library. */
export function dialFor(kind: string): Dial {
  kind = { 'info.app_volume': 'vol.app', 'info.front_volume': 'vol.front', 'info.mixer': 'vol.mixer', 'info.volume': 'vol.up', 'info.mic': 'mic.up' }[kind] ?? kind;
  const uses = (k: KnobPreset, x: string) => k.left.kind === x || k.right.kind === x;
  const same = S.presets.knobs.find((k) => uses(k, kind));
  if (same) return presetDial(same);
  if (kind.startsWith('media.')) return presetDial(S.presets.knobs.find((k) => uses(k, 'media.next'))!);
  if (kind.startsWith('vol.') || kind.startsWith('mic.')) return dialFor(kind.slice(0, 4) + 'up');
  return newDial({ press: newAction(kind) });
}

/** Builds a profile from the ready-made ones. */
export function addTemplate(x: ProfilePreset) {
  const p = newPage('Home');
  const tile = (t: Partial<Tile>): Tile => ({ ...newTile(), ...clone(t) });
  p.keys = x.keys.map(tile);
  p.strip = x.strip.map(tile);
  p.dials = x.dials.map((n) => presetDial(S.presets.knobs.find((k) => k.name === n)!));
  const prof: Profile = { id: uid(), name: x.name, apps: [...x.apps], pages: [p] };
  for (const t of [...p.keys, ...p.strip]) if (t?.press.kind === 'game.own') t.press.p = { ...t.press.p, key: freeKey(prof) };
  S.cfg.profiles.push(prof);
  goto(prof.id, p.id);
}

/** Puts an action from the library on a control. */
export function place(kind: string, s: Sel, p?: Record<string, any>) {
  if (s.type === 'dial') {
    const d = dialFor(kind);
    if (p) Object.assign(d.press, { p: { ...d.press.p, ...p } });
    // Every knob gets its own program.
    for (const x of [d.left, d.right, d.press]) if (x.kind === 'vol.mixer') x.p = { ...x.p, slot: s.i + 1 };
    if (d.name.startsWith('Mixer place')) d.name = `Mixer place ${s.i + 1}`;
    page().dials[s.i] = d;
  } else {
    const old = tileAt(s);
    const t = newTile(kind);
    if (p) t.press.p = { ...t.press.p, ...p };
    dress(t);
    if (kind === 'info.mixer' && s.type === 'strip') t.press.p = { ...t.press.p, slot: s.i + 1 };
    if (old) Object.assign(t, { bg: old.bg, title_color: old.title_color, title_size: old.title_size, title_pos: old.title_pos });
    if (kind === 'folder.enter') {
      const f = newPage('New folder', page().id);
      f.keys[0] = newTile('folder.back');
      profile().pages.push(f);
      t.press.p = { page: f.id };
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
  if (s.type === 'dial') page().dials[s.i] = newDial();
  else setTile(s, null);
}

/** Uses the program's own icon for a key, unless the user chose something else. */
export async function applyApp(t: Tile, app: { id: string; name: string }, oldName: string) {
  if (t.title && t.title === oldName) t.title = app.name;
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
  let quiet: ReturnType<typeof setTimeout>;
  on<number>('video_fps', (n) => { S.videoFps = n; clearTimeout(quiet); quiet = setTimeout(() => (S.videoFps = -1), 2500); });
  on<boolean>('asleep', (x) => (S.asleep = x));
  on<string[]>('sounds', (l) => (S.playing = l));
  on<number>('sound_volume', (v) => (S.cfg.settings.sound_volume = v));
  on<{ text: string }>('stream', (e) => (S.stream = e.text));
  on<[number, number]>('video_progress', ([at, all]) => { if (S.making) Object.assign(S.making, { at, all }); });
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
  S.presets = s.presets;
  S.sounds = s.sounds;
  S.profile = s.config.active_profile;
  S.page ||= profile().pages[0].id;
  Object.assign(S, {
    services: s.services, secrets: s.secrets, autostart: s.autostart, needsSetup: s.needs_setup, linux: s.linux,
    version: s.version, update: s.update, deviceError: s.device_error, ready: true,
  });
  icons.all = JSON.parse(await invoke<string>('icon_library'));
}

/** For search fields that should be ready to type in. */
export const focus = (el: HTMLElement) => el.focus();
