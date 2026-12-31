// Collects the installers from every system's build and writes latest.json,
// which the app reads to learn about new versions.
//
//   node tools/release.mjs <builds> <out> <version> <owner/repo> [notes file]
import fs from 'node:fs';
import path from 'node:path';

const [builds, out, version, repo, notes] = process.argv.slice(2);
const all = fs.readdirSync(builds, { recursive: true }).map((file) => path.join(builds, file)).filter((file) => fs.statSync(file).isFile());
// Under these names, whichever way each system's tools call them.
const wanted = [
  { from: 'windows-x86_64', ends: '-setup.exe', as: `Ryze_${version}_windows_x64-setup.exe`, keys: ['windows-x86_64', 'windows-x86_64-nsis'] },
  { from: 'linux-x86_64', ends: '.AppImage', as: `Ryze_${version}_linux_x64.AppImage`, keys: ['linux-x86_64', 'linux-x86_64-appimage'] },
  { from: 'linux-x86_64', ends: '.deb', as: `Ryze_${version}_linux_x64.deb`, keys: ['linux-x86_64-deb'] },
  { from: 'macos-aarch64', ends: '.app.tar.gz', as: `Ryze_${version}_macos_apple-silicon.app.tar.gz`, keys: ['darwin-aarch64', 'darwin-aarch64-app'] },
  { from: 'macos-x86_64', ends: '.app.tar.gz', as: `Ryze_${version}_macos_intel.app.tar.gz`, keys: ['darwin-x86_64', 'darwin-x86_64-app'] },
  { from: 'macos-aarch64', ends: '.dmg', as: `Ryze_${version}_macos_apple-silicon.dmg` },
  { from: 'macos-x86_64', ends: '.dmg', as: `Ryze_${version}_macos_intel.dmg` },
];
fs.mkdirSync(out, { recursive: true });
const platforms = {};
for (const { from, ends, as, keys = [] } of wanted) {
  const found = all.filter((file) => path.relative(builds, file).split(path.sep)[0].endsWith(from) && file.endsWith(ends));
  if (found.length !== 1) throw new Error(`${found.length} files for ${from} that end in ${ends}`);
  fs.copyFileSync(found[0], path.join(out, as));
  if (!keys.length) continue;
  const signature = fs.readFileSync(`${found[0]}.sig`, 'utf8').trim();
  if (!signature) throw new Error(`${found[0]} is not signed`);
  for (const key of keys) platforms[key] = { signature, url: `https://github.com/${repo}/releases/download/v${version}/${as}` };
}
const latest = { version, notes: notes ? fs.readFileSync(notes, 'utf8').trim() : '', pub_date: new Date().toISOString(), platforms };
fs.writeFileSync(path.join(out, 'latest.json'), JSON.stringify(latest, null, 2));
console.log(fs.readdirSync(out).join('\n'));
