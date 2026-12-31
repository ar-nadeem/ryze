// node run.mjs <uiDir> <shotDir> <scenario.mjs> <port>
import http from 'node:http'; import fs from 'node:fs'; import path from 'node:path'; import { spawn } from 'node:child_process'; import { pathToFileURL } from 'node:url';
const [uiDir, shots, scenario, portArg] = process.argv.slice(2); const port = Number(portArg);
const here = import.meta.dirname;
const types = { html: 'text/html', bin: 'application/octet-stream', js: 'text/javascript', css: 'text/css', svg: 'image/svg+xml', png: 'image/png', woff2: 'font/woff2', jpg: 'image/jpeg', mp4: 'video/mp4' };
const csp = JSON.parse(fs.readFileSync(path.join(uiDir, '..', 'tauri.conf.json'))).app.security.csp.replace('connect-src', "connect-src 'self'").replace('img-src', 'img-src http://media.localhost').replace('media-src', 'media-src http://media.localhost');
// http://media.localhost, as the app serves it: ids like v2x17 (video of camera 2) and s0x3 (screenshot).
const asked = { thumbs: 0 };
const media = async (p, q, r) => { const [, what, id] = p.split('/'); const cam = Number(id.match(/[vs](\d)x/)?.[1] ?? 0); const n = Number(id.match(/x\D*(\d+)/)?.[1] ?? 0);
  const send = (file, type) => { const size = fs.statSync(file).size; const m = /bytes=(\d+)-(\d*)/.exec(q.headers.range ?? '');
    if (!m) { r.writeHead(200, { 'content-type': type, 'content-length': size, 'accept-ranges': 'bytes' }); fs.createReadStream(file).pipe(r); return; }
    const first = Number(m[1]), last = Math.min(m[2] ? Number(m[2]) : size - 1, first + 1048575, size - 1);
    r.writeHead(206, { 'content-type': type, 'accept-ranges': 'bytes', 'content-range': `bytes ${first}-${last}/${size}`, 'content-length': last - first + 1 }); fs.createReadStream(file, { start: first, end: last }).pipe(r); };
  const jpg = path.join(here, 'frames', `${cam}-${String(n % 10 + 1).padStart(2, '0')}.jpg`);
  if (what === 'thumb') { asked.thumbs++; if (id.startsWith('nothumb')) return r.writeHead(500).end(); return send(jpg, 'image/jpeg'); }
  if (id.startsWith('broken') || id.startsWith('gone')) return r.writeHead(404).end('gone');
  if (id.startsWith('slow') && !media[id]) { await new Promise((a) => setTimeout(a, 5000)); media[id] = 1; }
  return id.includes('s' + cam + 'x') ? send(jpg, 'image/jpeg') : send(path.join(here, 'media', `${cam % 3}.mp4`), 'video/mp4'); };
const server = http.createServer((q, r) => { let p = new URL(q.url, 'http://x').pathname; if (q.headers.host === 'media.localhost') return media(p, q, r); if (p === '/') p = '/index.html';
  const f = path.join(p.startsWith('/frames/') ? here : uiDir, p); if (!fs.existsSync(f)) { r.writeHead(404).end(); return; }
  const body = fs.readFileSync(f); const range = /bytes=(\d+)-(\d*)/.exec(q.headers.range ?? ''); const from = Number(range?.[1] ?? 0); const to = range?.[2] ? Number(range[2]) + 1 : body.length; // Videos can only be scrubbed with ranges.
  r.writeHead(range ? 206 : 200, { 'content-type': types[f.split('.').pop()], 'content-security-policy': csp, 'accept-ranges': 'bytes', ...(range && { 'content-range': `bytes ${from}-${to - 1}/${body.length}` }) }).end(body.subarray(from, to)); }).listen(port, '127.0.0.1');
const profile = path.join(here, `profile-${port}`); fs.rmSync(profile, { recursive: true, force: true });
const edge = spawn('C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', ['--headless=new', '--remote-debugging-port=' + (port + 1), '--user-data-dir=' + profile, '--no-first-run', '--disable-extensions', '--disable-sync', '--disable-background-networking', '--disable-component-update', '--disable-gpu', '--disable-backgrounding-occluded-windows', '--disable-renderer-backgrounding', `--host-resolver-rules=MAP media.localhost:80 127.0.0.1:${port}`, '--autoplay-policy=no-user-gesture-required', '--window-size=1440,900', 'about:blank'], { stdio: 'ignore' });
// Edge must not outlive this run. Only this exact process is stopped.
const limit = setTimeout(() => { console.log('ERROR took longer than', process.env.LIMIT ?? 170, 's'); edge.kill(); process.exit(1); }, Number(process.env.LIMIT ?? 170) * 1000);
process.on('exit', () => edge.kill());
let target; for (let i = 0; i < 60 && !target; i++) { await new Promise(r => setTimeout(r, 250)); try { target = (await (await fetch(`http://127.0.0.1:${port + 1}/json`)).json()).find(t => t.type === 'page'); } catch {} }
const ws = new WebSocket(target.webSocketDebuggerUrl); await new Promise(r => ws.onopen = r);
let n = 0; const wait = new Map(); const problems = [];
ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id) { const w = wait.get(d.id); wait.delete(d.id); d.error ? w[1](new Error(d.error.message)) : w[0](d.result); }
  if (d.method === 'Runtime.exceptionThrown') problems.push(d.params.exceptionDetails.exception?.description ?? d.params.exceptionDetails.text);
  if (d.method === 'Log.entryAdded' && d.params.entry.level === 'error' && !d.params.entry.url?.includes('invalid.invalid') && !d.params.entry.url?.includes('nothumb') && !d.params.entry.url?.includes('/broken')) problems.push(d.params.entry.text); };
const send = (method, params = {}) => new Promise((a, b) => { wait.set(++n, [a, b]); ws.send(JSON.stringify({ id: n, method, params })); });
for (const d of ['Page', 'Runtime', 'Log']) await send(d + '.enable');
await send('Page.bringToFront'); // Or full screen is refused.
// Always half past nine in the evening, so that "today" holds the same files at any hour.
const clock = '{ const Real = Date, by = new Real(2026, 11, 29, 21, 30) - Real.now(); window.Date = class extends Real { constructor(...a) { a.length ? super(...a) : super(Real.now() + by); } static now() { return Real.now() + by; } }; }';
await send('Page.addScriptToEvaluateOnNewDocument', { source: clock });
await send('Page.addScriptToEvaluateOnNewDocument', { source: (process.env.MOCK === 'setnote' || /^(settings|notifications)/.test(path.basename(process.argv[4])) ? ['mock-setnote.js'] : ['mock.js', 'mock-extra.js']).map((f) => fs.readFileSync(path.join(here, f), 'utf8')).join('\n') });
const t = {
  asked, send, sleep: (ms) => new Promise(r => setTimeout(r, ms)),
  size: (width, height) => send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false }),
  go: async (q = '') => { await send('Page.navigate', { url: `http://127.0.0.1:${port}/${q}` }); for (let i = 0; i < 100; i++) { await t.sleep(150); if (await t.js(`!!document.querySelector('.shell,.login,.pip')`).catch(() => 0)) break; } await t.sleep(1300); },
  js: async (expression) => { const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true }); if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description); return r.result.value; },
  shot: async (name) => { const r = await send('Page.captureScreenshot', { format: 'png' }); fs.writeFileSync(path.join(shots, name + '.png'), Buffer.from(r.data, 'base64')); },
  at: (sel) => t.js(`(()=>{const r=document.querySelector(${JSON.stringify(sel)}).getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2]})()`),
  hover: async (sel) => { const [x, y] = await t.at(sel); await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y }); },
  click: async (sel) => { const [x, y] = await t.at(sel); for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) await send('Input.dispatchMouseEvent', { type, x, y, button: type === 'mouseMoved' ? 'none' : 'left', clickCount: 1 }); },
  key: async (key, code = key, vk = 0) => { for (const type of ['keyDown', 'keyUp']) await send('Input.dispatchKeyEvent', { type, key, code, windowsVirtualKeyCode: vk }); },
  // Waits until the expression is true, and says whether that happened.
  until: async (expression, ms = 4000) => { for (const end = Date.now() + ms; Date.now() < end; await t.sleep(50)) if (await t.js(expression)) return true; return false; },
  tap: async (key, vk = 0, modifiers = 0, text) => { const code = key.length === 1 ? 'Key' + key.toUpperCase() : key; await send('Input.dispatchKeyEvent', { type: 'keyDown', key, code, windowsVirtualKeyCode: vk, modifiers, text }); await send('Input.dispatchKeyEvent', { type: 'keyUp', key, code, windowsVirtualKeyCode: vk, modifiers }); await t.sleep(60); },
  press: async (x, y, modifiers = 0) => { for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) await send('Input.dispatchMouseEvent', { type, x, y, modifiers, button: type === 'mouseMoved' ? 'none' : 'left', clickCount: 1 }); },
  drag: async (from, to) => { const m = (type, [x, y], button = 'left') => send('Input.dispatchMouseEvent', { type, x, y, button, buttons: type === 'mouseReleased' ? 0 : 1, clickCount: 1 }); await m('mouseMoved', from, 'none'); await m('mousePressed', from); for (let i = 1; i <= 8; i++) { await m('mouseMoved', [from[0] + (to[0] - from[0]) * i / 8, from[1] + (to[1] - from[1]) * i / 8]); await t.sleep(20); } await m('mouseReleased', to); },
  text: (sel) => t.js(`document.querySelector(${JSON.stringify(sel)})?.textContent ?? null`),
  type: (text) => send('Input.insertText', { text }),
  check: (name, ok, extra = '') => { console.log(ok ? 'pass' : 'FAIL', name, extra); if (!ok) process.exitCode = 1; },
};
try { await (await import(pathToFileURL(path.resolve(scenario)))).default(t); } catch (e) { console.log('ERROR', e.message); process.exitCode = 1; }
console.log('page errors:', problems.length ? problems : 'none');
// Edge may be gone before it answers.
await Promise.race([send('Browser.close').catch(() => {}), t.sleep(2000)]); server.close(); clearTimeout(limit); setTimeout(() => process.exit(), 300);
