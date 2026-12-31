// The library, statistics and events of all cameras, for the two screens tested here.
(() => {
  const opt = Object.fromEntries(new URLSearchParams(location.search));
  const { s, emit, calls } = __mock; const cams = s.cameras.length ? s.cameras : [];
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const now = Date.now(); const two = (n) => String(n).padStart(2, '0');
  const stamp = (ts) => { const d = new Date(ts); return `${d.getFullYear()}${two(d.getMonth() + 1)}${two(d.getDate())}_${two(d.getHours())}${two(d.getMinutes())}${two(d.getSeconds())}`; };
  const count = opt.empty !== undefined ? 0 : Number(opt.lib ?? 240);
  const kinds = ['recording', 'screenshot', 'replay', 'recording', 'sd', 'screenshot', 'clip', 'recording', 'event'];
  let ts = now - 5 * 60e3;
  let items = Array.from({ length: count }, (_, i) => {
    ts -= (3 + (i * 37) % 90) * 60e3;
    const c = cams[(i * 5 + (i >> 3)) % cams.length] ?? { mac: '', name: 'Front porch' }; const k = kinds[i % kinds.length]; const cam = cams.indexOf(c);
    const label = c.name.replaceAll(' ', '_'); const shot = k === 'screenshot';
    const name = `${shot ? c.mac : label}${k === 'replay' ? '_last30s' : k === 'clip' ? '_clip' : ''}_${stamp(ts)}.${shot ? 'png' : 'mp4'}`;
    const special = { 12: 'broken-', 15: 'slow-', 16: 'nothumb-' }[i] ?? '';
    return { id: `${special}${shot ? 's' : 'v'}${Math.max(cam, 0)}x${i}`, kind: shot ? 'screenshot' : 'video', mac: c.mac, camera: c.name, ts, seconds: shot ? null : i % 11 === 10 ? null : 60, bytes: shot ? 1.4e6 : 8e6 + (i * 7919 % 97) * 1e6, name, width: shot ? 1920 : 2560, height: shot ? 1080 : 1440, source: k === 'clip' && i % 2 ? 'recording' : k }; // Half of the clips are from before clips had a source.
  });
  let failing = opt.libfail !== undefined, tick = 0;
  const wave = (f, a, b) => a + b * Math.sin(tick / f);
  const eventKinds = [['person', ['Person']], ['motion', ['Motion']], ['pet', ['Pet']], ['motion', ['Motion']], ['vehicle', ['Vehicle']], ['alarm', ['Smoke alarm']], ['package', ['Package']], ['motion', ['Motion']], ['sound', ['Sound']]];
  const extra = {
    async library({ kind }) {
      await sleep(Number(opt.liblag ?? 60));
      if (failing) throw 'The recordings folder can’t be read';
      return structuredClone(items.filter((i) => kind === 'all' || i.kind === kind));
    },
    async library_delete({ ids }) { await sleep(150); if (opt.delfail !== undefined) throw 'Stop the recording before you delete it'; items = items.filter((i) => !ids.includes(i.id)); emit('library', null); },
    async library_reveal() { await sleep(20); },
    async export_clip({ id, from, to }) {
      await sleep(Number(opt.explag ?? 500)); if (opt.expfail !== undefined) throw 'There is not enough space on the drive';
      const o = items.find((i) => i.id === id); const at = o.ts + from * 1000; const name = `${o.camera.replaceAll(' ', '_')}_clip_${stamp(at)}.mp4`;
      items = [...items, { ...o, id: `v0xclip${items.length}`, ts: at, seconds: to - from, name, source: 'clip', bytes: 2e6 }].sort((a, b) => b.ts - a.ts); emit('library', null); return `E:\\recordings\\videos\\${name}`;
    },
    async stats() {
      tick++; await sleep(30); if (__mock.statsfail) throw 'Couldn’t read the system’s counters';
      return { cpu_percent: Math.round(wave(3, 14, 6) * 10) / 10, memory_mb: Math.round(wave(9, 412, 25)), disk_free_gb: opt.nodisk !== undefined ? null : 212.4, library_bytes: 48.2e9,
        streams: cams.filter((c) => c.online).map((c, i) => ({ mac: c.mac, state: i === 3 ? 'retrying' : i === 4 ? 'connecting' : 'live', fps: i > 2 ? 0 : 19.8 - i * 4.9, kbps: i > 2 ? 0 : Math.round(wave(4 + i, 1800 - i * 400, 160)), width: i > 2 ? 0 : 2560 - i * 640, height: i > 2 ? 0 : 1440 - i * 360, frame_age_ms: i > 2 ? null : 40 + i * 900, reconnects: i, retry_in_ms: i === 3 ? 8000 : null, uptime_ms: 3.6e6 * (i + 1), last_error: i === 3 ? 'The camera stopped sending video' : null })) };
    },
    async search_events({ macs, from, to, kinds, limit }) {
      await sleep(Number(opt.evlag ?? 250)); if (s.offline) throw 'called while offline'; if (opt.evfail !== undefined) throw 'Session expired. Sign in again.'; if (opt.noev !== undefined || !cams.length) return [];
      return eventKinds.concat(eventKinds).map(([kind, labels], i) => ({ mac: cams[i * 2 % 5].mac, camera: cams[i * 2 % 5].name, event: { id: `ev${i % 9}`, ts: now - 4 * 60e3 - i * 47 * 60e3, kind, labels, has_picture: i !== 5, has_video: true } })).filter((e) => (!kinds.length || kinds.includes(e.event.kind)) && e.event.ts >= from && e.event.ts <= to).slice(0, limit);
    },
  };
  Object.assign(__mock, { repair() { failing = false; }, items: () => items, setItems(f) { items = f(items); emit('library', null); } });
  const base = window.__TAURI__.core.invoke;
  if (opt.rooms !== undefined) base('get_settings').then((v) => { v.rooms = { [cams[0].mac]: 'Outside', [cams[1].mac]: 'Outside', [cams[4].mac]: 'Upstairs' }; });
  if (opt.light !== undefined) base('get_settings').then((v) => { v.appearance = { theme: 'light', accent: opt.light || 'lamp' }; });
  window.__TAURI__.core.invoke = async (c, a = {}) => { if (!extra[c]) return base(c, a); calls.push([c, a]); return extra[c](a); };
})();
