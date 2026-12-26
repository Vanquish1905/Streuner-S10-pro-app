// Fails if the GUI names an icon that isn't in the bundled icon file.
import { readFileSync, readdirSync } from 'node:fs';
import { gunzipSync } from 'node:zlib';
const icons = JSON.parse(gunzipSync(readFileSync('src-tauri/assets/icons.json.gz')));
const files = ['src/App.svelte', ...readdirSync('src/ui').map((f) => `src/ui/${f}`)];
const bad = [];
for (const f of files) {
  const text = readFileSync(f, 'utf8');
  for (const [tag] of text.matchAll(/<Icon [^>]*?name=(?:"[^"]*"|\{[^}]*\})/g))
    for (const [, n] of tag.matchAll(/["']([a-z0-9:-]+)["']/g)) if (n !== 'sound' && !icons[n.includes(':') ? n : `lucide:${n}`]) bad.push(`${f}: ${n}`);
}
if (bad.length) { console.error('Missing icons:\n' + [...new Set(bad)].join('\n')); process.exit(1); }
