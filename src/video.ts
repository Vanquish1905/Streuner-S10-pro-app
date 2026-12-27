import { open } from '@tauri-apps/plugin-dialog';
import { S, call, toast, toBase64 } from './state.svelte';

export const VIDEOS = ['mp4', 'm4v', 'webm', 'mkv', 'mov', 'avi'];
const PICTURES = ['png', 'jpg', 'jpeg', 'webp', 'gif', 'bmp', 'svg'];
const [W, H, RATE, SECONDS] = [800, 480, 30, 60];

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
  S.making = { at: 0, all: 0 };
  const r = await call<string>('import_video', { path });
  S.making = null;
  return r;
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
    const all = Math.min(v.duration || SECONDS, SECONDS);
    if (!v.videoWidth || S.making === null) throw 0;
    S.making!.all = all;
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
  const c = Object.assign(document.createElement('canvas'), { width: W, height: H });
  const g = c.getContext('2d', { alpha: false })!;
  const k = Math.max(W / v.videoWidth, H / v.videoHeight);
  const [w, h] = [v.videoWidth * k, v.videoHeight * k];
  return new Promise<void>((done, fail) => {
    let last: { at: number; jpeg: Promise<string> } | null = null;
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
        else if (!over && v.paused && !v.ended) await v.play();
      });
      queue.catch(fail);
    };
    const finish = () => {
      if (over) return;
      over = true;
      if (last) batch.push({ end: Math.round(all * 1000), jpeg: last.jpeg });
      last = null;
      send();
      queue.then(done, fail);
    };
    const shot = (at: number) => {
      if (over) return;
      if (stopped() || at >= all) return finish();
      if (!last || at - last.at > 1 / RATE - 0.006) {
        if (last) batch.push({ end: Math.round(at * 1000), jpeg: last.jpeg });
        if (batch.length >= 8) send();
        g.drawImage(v, (W - w) / 2, (H - h) / 2, w, h);
        last = { at, jpeg: new Promise((ok, no) => c.toBlob((b) => (b ? toBase64(b).then((s) => ok(s.split(',').pop()!), no) : no()), 'image/jpeg', 0.8)) };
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
    v.play().catch(fail);
  });
}
