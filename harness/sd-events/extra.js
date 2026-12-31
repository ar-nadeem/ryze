// Fake SD cards, events of all cameras and camera settings, on top of mock.js.
(() => {
  const opt = Object.fromEntries(new URLSearchParams(location.search));
  const mock = window.__mock, base = window.__TAURI__.core.invoke;
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const M = 60e3, H = 3600e3;
  const mac = (i) => `2CAA8E0000${i}${i}`;
  const midnight = (ts) => { const d = new Date(ts); d.setHours(0, 0, 0, 0); return d.getTime(); };
  const slow = Number(opt.slow ?? 0);
  const sd = { saves: new Map(), ids: 0, fail: {}, tick: Number(opt.tick ?? 200), speed: Number(opt.speed ?? 20), open: new Map(), file: null };
  // A fragmented MP4 of a minute, cut into what comes before the first fragment and the fragments.
  const split = async () => {
    const bytes = new Uint8Array(await (await fetch('/frames/sd.mp4')).arrayBuffer()), view = new DataView(bytes.buffer);
    const init = [], parts = []; let from = 0;
    for (let at = 0; at < bytes.length;) {
      const size = view.getUint32(at), name = String.fromCharCode(...bytes.subarray(at + 4, at + 8));
      if (name === 'moof') from = at; else if (name === 'mdat') parts.push(bytes.slice(from, at + size)); else if (!parts.length) init.push(...bytes.subarray(at, at + size));
      at += size;
    }
    const mime = new TextEncoder().encode('video/mp4; codecs="avc1.42C016"'), header = new Uint8Array(10 + mime.length + init.length), h = new DataView(header.buffer);
    h.setUint32(0, 640, true); h.setUint32(4, 360, true); h.setUint16(8, mime.length, true); header.set(mime, 10); header.set(init, 10 + mime.length);
    return { header, parts };
  };
  const pack = (kind, start, capture, data) => {
    const out = new Uint8Array(21 + data.length), v = new DataView(out.buffer);
    v.setUint32(0, 17 + data.length, true); v.setUint8(4, kind); v.setBigUint64(5, BigInt(Math.round(start)), true); v.setBigInt64(13, BigInt(Math.round(capture)), true); out.set(data, 21); return out.buffer;
  };
  // Clips of a day: gaps of all sizes, made of whole minutes.
  const clipsOf = (day) => {
    const spans = [[0, 95], [97, 310], [330, 331], [345, 347], [360, 420], [431, 433], [450, 700], [702, 705], [720, 790], [801, 1010], [1022, 1024], [1050, 1290], [1300, 1440]];
    return spans.map(([a, b]) => ({ start: day + a * M, end: day + b * M }));
  };
  const cloud = [['person', ['Person']], ['motion', ['Motion']], ['sound', ['Sound']], ['pet', ['Barking', 'Sound']], ['package', ['Package delivered']], ['alarm', ['Smoke alarm']], ['vehicle', ['Vehicle']], ['doorbell', ['Doorbell']], ['other', ['Smart alert']]];
  const cams = mock.s.cameras;
  const start = Date.now();
  const events = Array.from({ length: 260 }, (_, i) => { const [kind, labels] = cloud[(i * 5 + (i >> 2)) % 9]; const c = cams[i % Math.max(1, cams.length)]; return c && { mac: c.mac, camera: c.name, event: { id: `s${i}`, ts: start - 4 * M - i * 47 * M, kind, labels, has_picture: i % 7 !== 3, has_video: i % 5 !== 2 } }; }).filter(Boolean);
  const T = (id, group, label, value, more = {}) => ({ id, group, label, kind: 'toggle', value, options: null, min: null, max: null, step: null, confirm: null, help: null, ...more });
  const controls = [
    T('night_vision', 'Picture', 'Night vision', 'auto', { kind: 'choice', options: [['auto', 'Auto'], ['on', 'On'], ['off', 'Off']].map(([value, label]) => ({ value, label })) }),
    T('night_trigger', 'Picture', 'Switch to night vision', null, { kind: 'choice', help: 'For automatic night vision', options: [{ value: 'dusk', label: 'At dusk' }, { value: 'dark', label: 'When it\'s dark' }] }),
    T('flip_horizontal', 'Picture', 'Flip left and right', false), T('flip_vertical', 'Picture', 'Flip upside down', false),
    T('fps', 'Picture', 'Frame rate', 20, { kind: 'range', min: 5, max: 30, step: 1, help: 'Frames per second. The camera may send fewer in the dark.' }),
    T('bitrate', 'Picture', 'Bitrate', null, { kind: 'range', min: 30, max: 240, step: 10, help: 'Kilobytes per second. Starting live video sets it back to the chosen quality.' }),
    T('ir_lights', 'Light', 'Infrared lights', true, { help: 'Lights you can\'t see, for night vision. Some cameras only switch the ones that reach far.' }),
    T('status_light', 'Light', 'Status light', true), T('spotlight', 'Light', 'Spotlight', null, { help: 'Only works if a spotlight is attached to the camera' }),
    T('motion_tagging', 'Detection', 'Motion tagging', false, { help: 'Draws a box around what moves' }),
    T('siren', 'Sound', 'Sound the siren', null, { kind: 'action', confirm: 'The camera will sound a loud siren until you stop it.' }), T('siren_off', 'Sound', 'Stop the siren', null, { kind: 'action' }),
    T('privacy_mode', 'Device', 'Privacy mode', false, { help: 'Turns the camera off, through the Wyze cloud' }),
    T('restart', 'Device', 'Restart the camera', null, { kind: 'action', confirm: 'The camera will be offline for about a minute.' }),
  ];
  const state = { sd, events, controls, search: null, sheet: null, set: null, picture: null, video: null, pictures: 0 };
  Object.assign(mock, { x: state, clipsOf, midnight });
  const api = {
    async sd_recordings({ mac: m, from, to }) {
      await sleep(slow || 350);
      if (sd.fail.recordings) throw sd.fail.recordings;
      if (m === mac(1)) throw 'The camera has no SD card';
      if (m === mac(2)) throw 'The camera is busy: another viewer is playing its SD card';
      const now = Date.now(), today = midnight(now), day = midnight(from);
      if (m === mac(3)) return { earliest: null, latest: null, clips: [] };
      const quiet = midnight(today - 12 * H);
      const busyDay = () => Array.from({ length: 168 }, (_, i) => ({ start: day + i * 8.5 * M + 2 * M, end: day + i * 8.5 * M + 2 * M + 12e3 + (i % 5) * 9e3 }));
      const nonstop = () => [{ start: day, end: day + 24 * H }];
      const clips = day === quiet || day < today - 6 * 24 * H ? [] : (m === mac(5) ? (opt.nonstop ? nonstop() : busyDay()) : clipsOf(day)).map((c) => ({ start: c.start, end: Math.min(c.end, to, now) })).filter((c) => c.end > c.start);
      return { earliest: today - 6 * 24 * H, latest: now, clips };
    },
    async save_sd({ mac: m, start, end }) {
      await sleep(120);
      if (sd.fail.save) throw sd.fail.save;
      const id = ++sd.ids, total_ms = end - start; let done_ms = 0;
      const tell = (state, detail = '') => mock.emit('sd_save', { id, mac: m, start, end, done_ms, total_ms, left_ms: done_ms ? (total_ms - done_ms) / sd.speed : null, state, detail });
      const timer = setInterval(() => {
        done_ms = Math.min(total_ms, done_ms + sd.tick * sd.speed);
        if (sd.fail.midway && done_ms > total_ms / 2) { clearInterval(timer); return tell('failed', sd.fail.midway); }
        if (done_ms >= total_ms) { clearInterval(timer); return tell('done'); }
        tell('running');
      }, sd.tick);
      sd.saves.set(id, () => { clearInterval(timer); tell('cancelled'); });
      return id;
    },
    async open_sd({ mac: m, start }) {
      await sleep(sd.openDelay ?? 300);
      if (sd.fail.open) throw sd.fail.open;
      sd.file ??= await split();
      const id = 1e6 + ++sd.ids; sd.open.set(id, { mac: m, start, next: -1, began: performance.now() }); return id;
    },
    async next_live({ id }) {
      if (id < 1e6) return base('next_live', { id });
      const o = sd.open.get(id); if (!o) throw 'That video is closed';
      if (o.next < 0) { o.next = 0; return pack(0, 0, 0, sd.file.header); }
      if (o.next >= sd.file.parts.length) return pack(4, 0, 0, new Uint8Array(0));
      // Two seconds ahead of real time, like a camera that sends a little early.
      const wait = o.next * 1000 - 2000 - (performance.now() - o.began); if (wait > 0) await sleep(wait);
      const i = o.next++; return pack(1, i * 1e6, (o.start + i * 1000) * 1000, sd.file.parts[i]);
    },
    async close_live({ id }) { if (id < 1e6) return base('close_live', { id }); sd.open.delete(id); return null; },
    async cancel_sd({ id }) { await sleep(150); sd.saves.get(id)?.(); return null; },
    async search_events({ macs, from, to, kinds, limit }) {
      await sleep(slow || 400);
      if (state.search) throw state.search;
      return structuredClone(events.filter((e) => (!macs.length || macs.includes(e.mac)) && (!kinds.length || kinds.includes(e.event.kind)) && e.event.ts >= from && e.event.ts <= to).slice(0, limit));
    },
    async event_picture({ id }) { state.pictures++; await sleep(150); const n = Number(id.slice(1)); if (state.picture) throw state.picture; if (n === 1) return new ArrayBuffer(0); return (await fetch(`/frames/${n % 6}-0${1 + n % 9}.jpg`)).arrayBuffer(); },
    async event_video({ id }) { await sleep(300); if (state.video) throw state.video; if (id === 's1') throw 'This video is no longer available'; return (await fetch('/frames/clip.mp4')).arrayBuffer(); },
    async camera_controls({ mac: m }) {
      await sleep(slow || 300);
      if (state.sheet) throw state.sheet;
      const c = cams.find((c) => c.mac === m);
      return structuredClone({ info: [['Model', c.model], ['Firmware', c.firmware], ['IP address', c.ip], ['MAC address', c.mac]].map(([label, value]) => ({ label, value })), controls: m === mac(5) ? [] : controls });
    },
    async set_camera_control({ id, value }) {
      await sleep(state.wait ?? 250);
      if (state.set) throw state.set;
      const c = controls.find((c) => c.id === id); if (c.kind !== 'action') c.value = value; return structuredClone(c);
    },
  };
  window.__TAURI__.core.invoke = async (c, a = {}) => { if (!api[c] || (c.startsWith('event_') && a.id[0] !== 's')) return base(c, a); if (c !== 'next_live') mock.calls.push([c, structuredClone(a)]); return api[c](a); };
})();
