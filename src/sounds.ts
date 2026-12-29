import { open } from '@tauri-apps/plugin-dialog';
import { S, call, goto, newDial, newPage, newTile, place, presetDial, profile, toast, toBase64, type Sel, type Sound } from './state.svelte';
import { getTools, link } from './video';

export const FILES = ['mp3', 'wav', 'ogg', 'flac', 'm4a', 'aac', 'opus', 'wma', 'mp4', 'webm', 'mkv', 'mov'];
export const MINE = 'My sounds';
/** A sound as the lists show it, own or ready-made. */
export type Entry = { file: string; name: string; icon: string; group: string; secs: number; mine?: Sound };

export const entries = (): Entry[] => [
  ...S.cfg.sounds.map((s) => ({ file: s.file, name: s.name, icon: s.icon || 'lucide:file-music', group: MINE, secs: (s.end || s.secs) - s.start, mine: s })),
  ...S.sounds.map((s) => ({ file: `s10:${s.id}`, name: s.name, icon: `lucide:${s.icon}`, group: s.group, secs: s.secs })),
];
export const groups = () => [...new Set(S.sounds.map((s) => s.group))];
export const isFav = (file: string) => S.cfg.sound_favs.includes(file);
export const toggleFav = (file: string) => (S.cfg.sound_favs = isFav(file) ? S.cfg.sound_favs.filter((x) => x !== file) : [...S.cfg.sound_favs, file]);
export const playing = (file: string) => S.playing.includes(file);
/** Only on this PC, so nobody else hears it. */
export const tryOut = (file: string) => call('play_sound', { file });
export const put = (e: Entry, s: Sel) => place('sound.play', s, { path: e.file });

function keep(s?: Sound | null): Sound | undefined {
  if (!s) return;
  const old = S.cfg.sounds.find((x) => x.file === s.file);
  if (old) toast(`You already have this sound: ${old.name}`, true);
  else S.cfg.sounds.unshift(s);
  return old ?? s;
}

async function add(name: string, data?: string): Promise<Sound | undefined> {
  const cancel = () => void call('stop_video');
  const go = async () => {
    S.making = { title: 'Adding your sound…', at: 0, all: 0, cancel };
    const r = await call<Sound | number | null>('add_sound', { name, data });
    S.making = null;
    return r;
  };
  let r = await go();
  if (typeof r === 'number') {
    S.making = { title: 'Getting FFmpeg, which reads this kind of file…', at: 0, all: r };
    const ok = await call('sound_tools');
    S.making = null;
    r = ok ? await go() : null;
  }
  return keep(typeof r === 'number' ? null : r);
}

export async function addFiles(): Promise<Sound | undefined> {
  const paths = await open({ multiple: true, filters: [{ name: 'Sounds and videos', extensions: FILES }] });
  let last;
  for (const p of paths ?? []) last = (await add(p)) ?? last;
  return last;
}
export async function addDropped(files: FileList): Promise<Sound | undefined> {
  let last;
  for (const f of files) {
    if (f.size > 200 << 20) toast(`${f.name} is too big to drop. Use "Add files" for it.`);
    else last = (await add(f.name, await toBase64(f))) ?? last;
  }
  return last;
}

/** The sound of a link, or how many MB have to be downloaded first. */
export async function addLink(url: string, agreed: boolean): Promise<{ sound?: Sound; mb?: number }> {
  if (agreed && !(await getTools(url))) return {};
  const r = await link(url);
  if (!r?.name) return { mb: r?.mb };
  S.making = { title: 'Getting the sound…', at: 0, all: 0, cancel: () => void call('stop_video') };
  const s = await call<Sound | null>('link_sound', { url });
  S.making = null;
  return { sound: keep(s) };
}

/** New pages with these sounds, ten on each, plus stop and volume. */
export function makePages(list: Entry[], names: boolean) {
  const pages = [];
  for (let i = 0; i < Math.min(list.length, 100); i += 10) {
    const p = newPage(list.length > 10 ? `Sounds ${i / 10 + 1}` : 'Sounds');
    list.slice(i, i + 10).forEach((e, k) => {
      const t = newTile('sound.play');
      t.press.p = { ...t.press.p, path: e.file };
      p.keys[k] = Object.assign(t, { icon: e.icon, icon_auto: true, title: names ? e.name : '' });
    });
    p.strip[0] = newTile('sound.volume');
    p.strip[3] = newTile('sound.stop');
    const k = S.presets.knobs.find((x) => x.name === 'Soundboard volume');
    p.dials[0] = k ? presetDial(k) : newDial();
    pages.push(p);
  }
  profile().pages.push(...pages);
  goto(S.profile, pages[0].id);
  S.board = false;
}
/** Lists only show symbols, not pictures. */
export const symbol = (e: Entry) => (e.icon.startsWith('file:') ? 'file-music' : e.icon);
