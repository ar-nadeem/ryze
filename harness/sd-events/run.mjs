// node run.mjs <uiDir> <shotDir> <scenario.mjs> <port>
import http from 'node:http'; import fs from 'node:fs'; import path from 'node:path'; import { spawn } from 'node:child_process'; import { pathToFileURL } from 'node:url';
const [uiDir, shots, scenario, portArg] = process.argv.slice(2); const port = Number(portArg);
const here = import.meta.dirname;
const types = { html: 'text/html', js: 'text/javascript', css: 'text/css', svg: 'image/svg+xml', png: 'image/png', woff2: 'font/woff2', jpg: 'image/jpeg', mp4: 'video/mp4', bin: 'application/octet-stream' };
const csp = JSON.parse(fs.readFileSync(path.join(uiDir, '..', 'tauri.conf.json'))).app.security.csp.replace('connect-src', "connect-src 'self'");
const server = http.createServer((q, r) => { let p = new URL(q.url, 'http://x').pathname; if (p === '/') p = '/index.html';
  const f = path.join(p.startsWith('/frames/') ? here : uiDir, p); if (!fs.existsSync(f)) { r.writeHead(404).end(); return; }
  r.writeHead(200, { 'content-type': types[f.split('.').pop()], 'content-security-policy': csp }).end(fs.readFileSync(f)); }).listen(port, '127.0.0.1');
const profile = path.join(here, `profile-${port}`); fs.rmSync(profile, { recursive: true, force: true });
const edge = spawn('C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', ['--headless=new', '--remote-debugging-port=' + (port + 1), '--user-data-dir=' + profile, '--no-first-run', '--window-size=1440,900', 'about:blank'], { stdio: 'ignore' });
let target; for (let i = 0; i < 60 && !target; i++) { await new Promise(r => setTimeout(r, 250)); try { target = (await (await fetch(`http://127.0.0.1:${port + 1}/json`)).json()).find(t => t.type === 'page'); } catch {} }
const ws = new WebSocket(target.webSocketDebuggerUrl); await new Promise(r => ws.onopen = r);
let n = 0; const wait = new Map(); const problems = [];
ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id) { const w = wait.get(d.id); wait.delete(d.id); d.error ? w[1](new Error(d.error.message)) : w[0](d.result); }
  if (d.method === 'Runtime.exceptionThrown') problems.push(d.params.exceptionDetails.exception?.description ?? d.params.exceptionDetails.text);
  if (d.method === 'Log.entryAdded' && d.params.entry.level === 'error' && !d.params.entry.url?.includes('invalid.invalid')) problems.push(d.params.entry.text + ' ' + d.params.entry.url); };
const send = (method, params = {}) => new Promise((a, b) => { wait.set(++n, [a, b]); ws.send(JSON.stringify({ id: n, method, params })); });
for (const d of ['Page', 'Runtime', 'Log']) await send(d + '.enable');
await send('Page.addScriptToEvaluateOnNewDocument', { source: `{ const Real = Date, start = new Real(2026, 11, 29, 21, 30), by = start - Real.now(); window.Date = class extends Real { constructor(...a) { a.length ? super(...a) : super(Real.now() + by); } static now() { return Real.now() + by; } }; }\n` + fs.readFileSync(path.join(here, 'mock.js'), 'utf8') + '\n' + fs.readFileSync(path.join(here, 'extra.js'), 'utf8') });
const t = {
  send, sleep: (ms) => new Promise(r => setTimeout(r, ms)),
  size: (width, height) => send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false }),
  go: async (q = '') => { await send('Page.navigate', { url: `http://127.0.0.1:${port}/${q}` }); await t.until(`document.querySelector('#shell') && !document.querySelector('#shell').hidden`, 20000); await t.sleep(700); },
  js: async (expression) => { const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true }); if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description); return r.result.value; },
  shot: async (name) => { const r = await send('Page.captureScreenshot', { format: 'png' }); fs.writeFileSync(path.join(shots, name + '.png'), Buffer.from(r.data, 'base64')); },
  at: (sel) => t.js(`(()=>{const r=document.querySelector(${JSON.stringify(sel)}).getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2]})()`),
  hover: async (sel) => { const [x, y] = await t.at(sel); await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y }); },
  click: async (sel) => { const [x, y] = await t.at(sel); for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) await send('Input.dispatchMouseEvent', { type, x, y, button: type === 'mouseMoved' ? 'none' : 'left', clickCount: 1 }); },
  key: async (key, code = key, vk = 0) => { for (const type of ['keyDown', 'keyUp']) await send('Input.dispatchKeyEvent', { type, key, code, windowsVirtualKeyCode: vk }); },
  mouse: (type, x, y, more = {}) => send('Input.dispatchMouseEvent', { type, x, y, button: type === 'mouseMoved' && !more.buttons ? 'none' : 'left', buttons: type === 'mousePressed' ? 1 : 0, clickCount: 1, ...more }),
  wheel: (x, y, deltaX, deltaY) => send('Input.dispatchMouseEvent', { type: 'mouseWheel', x, y, deltaX, deltaY }),
  text: (sel) => t.js(`document.querySelector(${JSON.stringify(sel)})?.innerText ?? null`),
  until: async (expression, ms = 6000) => { const end = Date.now() + ms; while (Date.now() < end) { try { if (await t.js(expression)) return true; } catch {} await t.sleep(60); } return false; },
  keys: (key, code, vk, modifiers = 0) => (async () => { for (const type of ['keyDown', 'keyUp']) await send('Input.dispatchKeyEvent', { type, key, code, windowsVirtualKeyCode: vk, modifiers, ...(type === 'keyDown' && key.length === 1 ? { text: key } : {}) }); })(),
  type: (text) => send('Input.insertText', { text }),
  check: (name, ok, extra = '') => { console.log(ok ? 'pass' : 'FAIL', name, extra); if (!ok) process.exitCode = 1; },
};
try { await (await import(pathToFileURL(path.resolve(scenario)))).default(t); } catch (e) { console.log('ERROR', e.message); process.exitCode = 1; }
console.log('page errors:', problems.length ? problems : 'none');
await send('Browser.close').catch(() => {}); server.close(); setTimeout(() => process.exit(), 300);
