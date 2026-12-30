import { open } from '@tauri-apps/plugin-dialog';
import { S, call, toast, toBase64 } from './state.svelte';

export const VIDEOS = ['mp4', 'm4v', 'webm', 'mkv', 'mov', 'avi'];
const PICTURES = ['png', 'jpg', 'jpeg', 'webp', 'gif', 'bmp', 'svg'];
const [W, H, SIDE, RATE, SHORT] = [800, 480, 1600, 30, 120];

const isVideo = (name: string) => VIDEOS.includes(name.split('.').pop()!.toLowerCase());

/** Asked beforehand, because a file can only be chosen right after a click. */
let ffmpeg = false;
export const prepare = () => call<boolean>('has_ffmpeg').then((x) => (ffmpeg = !!x));

/** Lets the user choose a picture or, where that makes sense, a video. Gives back its name inside the app. */
export async function choose(videos: boolean): Promise<string | undefined> {
  if (videos && !ffmpeg) {
    // Without FFmpeg this window reads the video, and for that it needs the file itself.
    const f = await new Promise<File | undefined>((done) => {
      const i = document.createElement('input');
      i.type = 'file';
      i.accept = [...PICTURES, ...VIDEOS].map((x) => `.${x}`).join(',');
      i.hidden = true;
      i.onchange = () => { done(i.files?.[0]); i.remove(); };
      i.oncancel = () => { done(undefined); i.remove(); };
      document.body.append(i); // otherwise it may be cleaned up while the user is still choosing
      i.click();
    });
    return f && take(f, true);
  }
  const path = await open({ filters: [{ name: videos ? 'Pictures and videos' : 'Pictures', extensions: videos ? [...PICTURES, ...VIDEOS] : PICTURES }] });
  if (!path) return;
  if (!isVideo(path)) return call('import_picture', { path, moving: videos });
  S.making = { at: 0, all: 0, cancel: () => void call('stop_video') };
  const r = await call<string | null>('import_video', { path });
  S.making = null;
  return r ?? undefined;
}

/** A name as [its view, the picture itself]; see `View` in config.rs. */
export function cutView(name: string): [string, string] {
  const i = name.startsWith('view:') ? name.indexOf('|') + 1 : 0;
  return [name.slice(0, i), name.slice(i)];
}
export const isLink = (name: string) => cutView(name)[1].startsWith('url:');
export const site = (name: string) => { const u = cutView(name)[1].slice(4); try { return new URL(u).hostname.replace(/^www\./, ''); } catch { return u; } };

/** Checks a pasted link. Gives back the background's name, or how much has to be downloaded first. */
export async function link(url: string): Promise<{ name?: string; mb?: number } | undefined> {
  const r = await call<[string, number]>('check_stream', { url });
  return r && (r[1] ? { mb: r[1] } : { name: `url:${r[0]}` });
}

export async function getTools(url: string): Promise<boolean> {
  S.making = { title: 'Getting the video helpers…', at: 0, all: 0 };
  const ok = await call<boolean>('get_stream_tools', { url });
  S.making = null;
  if (ok) prepare();
  return !!ok;
}

/** Reads a chosen or dropped file. */
export async function take(f: File, videos: boolean): Promise<string | undefined> {
  if (!f.type.startsWith('video/') && !isVideo(f.name)) return call('import_picture', { data: await toBase64(f), moving: videos });
  if (!videos) return void toast('A video can be used behind the keys, but not here.');
  if (!S.making) return record(f);
}

/** Plays the video once and keeps every picture. */
async function record(f: File): Promise<string | undefined> {
  const v = document.createElement('video');
  const url = URL.createObjectURL(f);
  Object.assign(v, { muted: true, playsInline: true, preload: 'auto' });
  let stop = false;
  const m = { at: 0, all: 0, video: v, cancel: () => { stop = true; S.making = null; } };
  let name: string | null | undefined;
  try {
    S.making = m;
    await new Promise<void>((ok, no) => { v.onloadeddata = () => ok(); v.onerror = () => no(); setTimeout(no, 15000); v.src = url; });
    const all = v.duration || Infinity; // some files don't tell
    if (!v.videoWidth || S.making === null) throw 0;
    S.making!.all = Number.isFinite(all) ? all : 0;
    if ((await call('film_start')) === undefined) return;
    await play(v, all, () => stop);
    name = await call<string | null>('film_end', { keep: !stop });
  } catch {
    if (!stop) toast(S.linux ? 'This video can\'t be read. Install FFmpeg with your package manager and try again.' : 'Windows can\'t play this video. An MP4 file with H.264 always works.');
    call('film_end', { keep: false });
  } finally {
    v.pause();
    v.removeAttribute('src');
    URL.revokeObjectURL(url);
    S.making = null;
  }
  return name ?? undefined;
}

function play(v: HTMLVideoElement, all: number, stopped: () => boolean) {
  // Long videos would take too much space with all their pictures.
  const rate = all <= SHORT ? RATE : Math.min(RATE, Math.max(15, S.cfg.settings.video_fps));
  const quality = all <= SHORT ? 0.8 : 0.7;
  // Windows' player also works faster, up to about the pictures a screen shows in a second.
  let speed = S.linux ? 1 : 48 / rate;
  const k = Math.max(W / v.videoWidth, H / v.videoHeight);
  const [w, h] = [v.videoWidth * k, v.videoHeight * k];
  // What sticks out of the panel is kept, so it can still be moved.
  const c = Object.assign(document.createElement('canvas'), { width: Math.min(SIDE, Math.round(w)), height: Math.min(SIDE, Math.round(h)) });
  const g = c.getContext('2d', { alpha: false })!;
  return new Promise<void>((done, fail) => {
    // Pausing right after starting is no problem.
    const halted = (e: any) => { if (e?.name !== 'AbortError') fail(e); };
    let last: { at: number; jpeg: Promise<string> } | null = null;
    let [due, from, count] = [0, 0, 0];
    let batch: { end: number; jpeg: Promise<string> }[] = [];
    let queue = Promise.resolve();
    let [waiting, over] = [0, false];
    const send = () => {
      const b = batch;
      batch = [];
      waiting += b.length;
      if (waiting > 24) v.pause(); // slower PCs get the time they need
      queue = queue.then(async () => {
        const shots = await Promise.all(b.map(async (x) => ({ end: x.end, jpeg: await x.jpeg })));
        const more = shots.length ? await call<boolean>('film_add', { shots }) : true;
        waiting -= b.length;
        if (!more) finish();
        else resume();
      });
      queue.catch(fail);
    };
    const resume = () => { if (!over && v.paused && !v.ended && !document.hidden && waiting <= 24) v.play().catch(halted); };
    // A hidden window gets no pictures, so wait until it is back.
    const seen = () => (document.hidden ? v.pause() : resume());
    document.addEventListener('visibilitychange', seen);
    const finish = () => {
      if (over) return;
      over = true;
      document.removeEventListener('visibilitychange', seen);
      if (last) batch.push({ end: Math.round((Number.isFinite(all) ? all : last.at + 1 / rate) * 1000), jpeg: last.jpeg });
      last = null;
      send();
      queue.then(done, fail);
    };
    const shot = (at: number) => {
      if (over) return;
      if (stopped() || at >= all) return finish();
      if (!last || at > due - 0.006) {
        due = at - due < 1 / rate ? due + 1 / rate : at + 1 / rate;
        count++;
        if (at - from > 2) {
          // Too many left out? Then this PC needs a little more time.
          if (count < (at - from) * rate * 0.8 && speed > 1) v.playbackRate = speed = Math.max(1, speed * 0.75);
          [from, count] = [at, 0];
        }
        if (last) batch.push({ end: Math.round(at * 1000), jpeg: last.jpeg });
        if (batch.length >= 8) send();
        g.drawImage(v, (c.width - w) / 2, (c.height - h) / 2, w, h);
        last = { at, jpeg: new Promise((ok, no) => c.toBlob((b) => (b ? toBase64(b).then((s) => ok(s.split(',').pop()!), no) : no()), 'image/jpeg', quality)) };
        if (S.making) S.making.at = at;
      }
      next();
    };
    const next = () => ('requestVideoFrameCallback' in v
      ? v.requestVideoFrameCallback((_, i) => shot(i.mediaTime))
      : requestAnimationFrame(() => shot((v as HTMLVideoElement).currentTime)));
    v.onended = finish;
    v.onerror = () => fail();
    next();
    v.playbackRate = speed;
    v.play().catch(halted);
  });
}
