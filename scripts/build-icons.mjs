// Packs the Lucide icon set and a few app logos into one small file for the renderer.
import { readFileSync, writeFileSync } from 'node:fs';
import { gzipSync } from 'node:zlib';
import * as simple from 'simple-icons';

const root = new URL('../node_modules/lucide-static/', import.meta.url);
const nodes = JSON.parse(readFileSync(new URL('icon-nodes.json', root)));
const tags = JSON.parse(readFileSync(new URL('tags.json', root)));
const catalog = JSON.parse(readFileSync(new URL('../shared/actions.json', import.meta.url)));

const out = {};
for (const [name, els] of Object.entries(nodes)) {
  const body = els
    .map(([t, a]) => `<${t} ${Object.entries(a).filter(([k]) => k !== 'key').map(([k, v]) => `${k}="${v}"`).join(' ')}/>`)
    .join('');
  out[`lucide:${name}`] = [body, (tags[name] ?? []).slice(0, 6).join(' ')];
}
const brands = `discord obsstudio spotify twitch youtube youtubemusic steam epicgames github gitlab gmail
  googlechrome firefoxbrowser brave telegram whatsapp signal messenger instagram tiktok x reddit netflix
  crunchyroll soundcloud applemusic tidal figma blender notion obsidian trello linear jira zoom
  googledrive dropbox nextcloud plex jellyfin homeassistant philipshue ea ubisoft riotgames valorant
  leagueoflegends counterstrike roblox gogdotcom battledotnet playstation patreon kofi streamlabs
  wikipedia googlemaps googlecalendar vlcmediaplayer gimp inkscape krita audacity davinciresolve docker
  linux ubuntu archlinux fedora steamdeck claude mastodon bluesky threads pinterest paypal`.split(/\s+/);
for (const slug of brands) {
  const i = simple['si' + slug[0].toUpperCase() + slug.slice(1)];
  if (!i) { console.warn('no logo:', slug); continue; }
  // Logos that are almost black would vanish on dark keys.
  const n = parseInt(i.hex, 16);
  const dark = ((n >> 16) * 3 + ((n >> 8) & 255) * 6 + (n & 255)) / 10 < 60;
  out[`brand:${slug}`] = [`<path fill="#${dark ? 'ffffff' : i.hex}" d="${i.path}"/>`, i.title];
}
for (const c of catalog)
  for (const n of [c.icon, ...c.actions.flatMap((a) => [a.icon, a.icon_on])]) {
    if (n && !out[n.includes(':') ? n : `lucide:${n}`]) throw new Error('catalog uses unknown icon ' + n);
  }
const gz = gzipSync(JSON.stringify(out), { level: 9 });
writeFileSync(new URL('../src-tauri/assets/icons.json.gz', import.meta.url), gz);
console.log(Object.keys(out).length, 'icons,', gz.length >> 10, 'KB');
