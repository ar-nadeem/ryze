// Stand-in for the Rust side, used only by this test page.
(() => {
  const names = [['Front porch','WYZE_CAKP2JFUS'],['Driveway','HL_CAM4'],['Back garden gate and shed','WYZEC1-JZ'],['Garage','HL_CAM3P'],['Nursery','WYZECP1_JEF'],['Side alley','WVOD1']];
  const opt = Object.fromEntries(new URLSearchParams(location.search));
  const n = Number(opt.n ?? 6);
  const cameras = names.slice(0, n).map(([name, model], i) => ({ mac: `2CAA8E0000${i}${i}`, name, model, firmware: `4.36.13.${i}`, ip: `192.168.1.${20 + i}`, online: i !== 4, streamable: i !== 4 }));
  const s = { signed_in: opt.login === undefined, email: 'sam@example.com', exchanging: false, auth_error: null, cameras: opt.loading !== undefined ? [] : cameras, loaded: opt.loading === undefined, fetching: opt.loading !== undefined, fetch_error: null, offline: false, offline_ready: opt.ready !== undefined };
  let update = { step: 'idle', version: '', notes: '', percent: null, problem: '' };
  const recs = new Map(); let rev = 0;
  const handlers = {}; const emit = (e, payload) => (handlers[e] ?? []).forEach((f) => f({ payload: structuredClone(payload) }));
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  let recStart = 0; const calls = [];
  const snap = () => ({ ...s, rev: ++rev, recordings: [...recs].map(([mac, t]) => ({ mac, elapsed_ms: performance.now() - t })) });
  const push = () => emit('state', snap());
  const now = Date.now();
  let settings = { network: { offline: false }, startup: { welcomed: opt.welcome === undefined } }; // The rest is defaults.
  // Live video and SD playback from frames/live.bin, at the speed of the clock.
  const live = { open: new Map(), next: 1, delay: 0, refuse: null, silent: false, cut: false, mime: null, end: Infinity, log: [] };
  let pieces; const loadPieces = async () => { const b = await (await fetch('/frames/live.bin')).arrayBuffer(); const v = new DataView(b); const all = [];
    for (let at = 0; at < b.byteLength;) { const n = v.getUint32(at, true) + 4; all.push({ kind: v.getUint8(at + 4), t: Number(v.getBigInt64(at + 13, true)) / 1000, bytes: new Uint8Array(b, at, n) }); at += n; } return all; };
  const openLive = async (mac, start) => { live.log.push(['open', mac, start]); await sleep(60); if (live.refuse) throw live.refuse; pieces ??= await loadPieces(); const id = live.next++; live.open.set(id, { mac, begun: performance.now() - (start ? 0 : 400), at: 0, start: start ?? Date.now() - 400 - live.delay }); return id; };
  let talking = null;
  const none = { value: null, options: null, min: null, max: null, step: null, confirm: null, help: null };
  const sheet = [
    { ...none, id: 'night_vision', group: 'Picture', label: 'Night vision', kind: 'choice', value: 'auto', options: [{ value: 'on', label: 'On' }, { value: 'off', label: 'Off' }, { value: 'auto', label: 'Automatic' }] },
    { ...none, id: 'flip_horizontal', group: 'Picture', label: 'Mirror the picture', kind: 'toggle', value: false },
    { ...none, id: 'status_light', group: 'Light', label: 'Status light', kind: 'toggle', value: true },
    { ...none, id: 'spotlight', group: 'Light', label: 'Spotlight', kind: 'toggle', help: 'The camera only takes this, and never says what it is.' },
    { ...none, id: 'motion_tagging', group: 'Detection', label: 'Motion tagging', kind: 'toggle', value: false },
    { ...none, id: 'later', group: 'Detection', label: 'From a newer backend', kind: 'hologram', value: null },
    { ...none, id: 'siren', group: 'Sound', label: 'Sound the siren', kind: 'action', confirm: 'The camera will sound a loud siren until you stop it.' },
    { ...none, id: 'restart', group: 'Device', label: 'Restart the camera', kind: 'action', confirm: 'The camera will be offline for about a minute.' },
  ];
  const api = {
    open_live: ({ mac }) => openLive(mac), open_sd: ({ mac, start }) => openLive(mac, start),
    close_live({ id }) { live.log.push(['close', id]); live.open.delete(id); },
    async next_live({ id }) { const o = live.open.get(id); if (!o) throw 'The camera was disconnected';
      if (live.cut) { live.cut = false; live.open.delete(id); throw 'The camera was disconnected'; }
      for (let i = 0; i < 20; i++) { const until = performance.now() - o.begun; const out = [];
        while (!live.silent && (o.at < pieces.length || live.loop) && pieces[o.at % pieces.length].t + Math.floor(o.at / pieces.length) * 40000 <= Math.min(until, live.end)) { const round = Math.floor(o.at / pieces.length) * 40; const raw = pieces[o.at++ % pieces.length]; const p = { ...raw, t: raw.t + round * 1000 }; let c = p.bytes.slice(); const v = new DataView(c.buffer);
          if (round && p.kind) { v.setBigUint64(5, v.getBigUint64(5, true) + BigInt(round * 1e6), true); // The same clip again, later: move the fragment's own time too.
            for (let i = 21; i < 200; i++) if (c[i] === 116 && c[i + 1] === 102 && c[i + 2] === 100 && c[i + 3] === 116) { const add = round * (p.kind === 3 ? 16000 : 90000); if (c[i + 4]) v.setBigUint64(i + 8, v.getBigUint64(i + 8) + BigInt(add)); else v.setUint32(i + 8, v.getUint32(i + 8) + add); break; } }
          if (p.kind === 0 && live.mime) { const n = v.getUint16(29, true); const m = new TextEncoder().encode(live.mime); const d = new Uint8Array(c.length - n + m.length); d.set(c.subarray(0, 31)); d.set(m, 31); d.set(c.subarray(31 + n), 31 + m.length); const w = new DataView(d.buffer); w.setUint32(0, d.length - 4, true); w.setUint16(29, m.length, true); c = d; }
          else v.setBigInt64(13, BigInt(Math.round((o.start + p.t) * 1000)), true); out.push(c); }
        if (until > live.end && !out.length) { const c = new Uint8Array(21); new DataView(c.buffer).setUint32(0, 17, true); c[4] = 4; return c.buffer; }
        if (out.length) return new Blob(out).arrayBuffer(); await sleep(50); }
      return new ArrayBuffer(0); },
    async start_talk({ mac }) { await sleep(120); if (live.talkError) throw live.talkError; talking = setInterval(() => emit('talk', { mac, level: Math.random() }), 100); },
    stop_talk() { clearInterval(talking); if (talking) emit('talk', { mac: '', level: null, error: null }); talking = null; },
    audio_devices: () => ({ microphones: [{ id: 'm1', name: 'Headset microphone' }], speakers: [{ id: 's1', name: 'Desk speakers' }] }),
    async sd_recordings({ from }) { await sleep(900); const h = 3600e3; return { earliest: from - 86400e3 * 5, latest: now, clips: [[1, 1.4], [2, 5.5], [7, 7.05], [8, 13], [18, 22]].map(([a, b]) => ({ start: from + a * h, end: from + b * h })) }; },
    save_sd: ({ mac, start, end }) => { const id = live.next++; let done = 0; const total = end - start; const go = setInterval(() => { done = Math.min(total, done + total / 10); emit('sd_save', { id, mac, start, end, done_ms: done, total_ms: total, state: done < total ? 'running' : 'done', detail: '' }); if (done >= total) clearInterval(go); }, 300); return id; },
    cancel_sd() {},
    async camera_controls() { await sleep(400); return { info: [{ label: 'Firmware', value: '4.36.13.0' }, { label: 'Wi-Fi signal', value: 'Good (-52 dBm)' }], controls: sheet }; },
    async set_camera_control({ id, value }) { await sleep(250); const c = sheet.find((c) => c.id === id); if (c.kind !== 'action') c.value = value; return c; },
    async search_events({ macs, limit }) { const all = []; for (const c of cameras) if (!macs.length || macs.includes(c.mac)) for (const event of await api.load_events({ mac: c.mac }).catch(() => [])) all.push({ mac: c.mac, camera: c.name, event }); return all.sort((a, b) => b.event.ts - a.event.ts).slice(0, limit); },
    init: () => [snap(), []],
    async next_frame({ mac, focus, after }) {
      const i = cameras.findIndex((c) => c.mac === mac);
      if (i === 3 && opt.stall !== 'no') { await sleep(500); return new ArrayBuffer(0); }
      await sleep(focus ? 60 : 100);
      const id = Math.floor(performance.now() / 100) + 1;
      const jpg = await (await fetch(`/frames/${i}-${String((id % 10) + 1).padStart(2, '0')}.jpg`)).arrayBuffer();
      const out = new Uint8Array(8 + jpg.byteLength); new DataView(out.buffer).setBigUint64(0, BigInt(id), true); out.set(new Uint8Array(jpg), 8); return out.buffer;
    },
    set_focus() {},
    async load_events({ mac }) { await sleep(700); if (mac.endsWith('11')) return []; if (mac.endsWith('22')) throw 'Session expired: please refresh';
      const kinds = [['person', ['Person']], ['motion', ['Motion']], ['sound', ['Sound']], ['pet', ['Barking', 'Sound']], ['package', ['Package']], ['alarm', ['Smoke alarm']], ['motion', ['Motion']], ['vehicle', ['Vehicle']], ['other', ['Other alert']]];
      return kinds.map(([kind, labels], i) => ({ id: `ev${i}`, ts: now - i * 7.3 * 3600e3 - 6e5, kind, labels, has_picture: i !== 5, has_video: i % 4 !== 2 })); },
    async event_picture({ id }) { await sleep(200); if (id === 'ev1') return new ArrayBuffer(0); if (id === 'ev3') throw 'Network error'; return (await fetch('/frames/0-01.jpg')).arrayBuffer(); },
    async event_video({ id }) { await sleep(300); if (id === 'ev3') throw 'This video is no longer available'; return (await fetch('/frames/clip.mp4')).arrayBuffer(); },
    async set_offline({ on }) { s.offline = on; push(); },
    update_status: () => update, async check_update() { update = { ...update, step: 'checking' }; emit('update', update); await sleep(300); update = { ...update, step: window.__newVersion ? 'available' : 'newest', version: window.__newVersion ?? '', notes: 'Faster start\nNew colours' }; emit('update', update); return update; },
    async install_update() { for (const percent of [10, 55, 100]) { update = { ...update, step: 'downloading', percent }; emit('update', update); await sleep(400); } update = { ...update, step: 'failed', problem: 'The connection was lost' }; emit('update', update); return update; },
    get_settings: () => settings,
    // Like the real one: refuses offline mode while no camera details are saved.
    async set_settings({ settings: next }) {
      await sleep(80);
      const on = next.network.offline;
      if (on && !s.signed_in && !s.offline_ready) { emit('settings', settings); throw 'Sign in once first, so the app can learn how to reach your cameras'; }
      if (on !== s.offline) { Object.assign(s, { offline: on, signed_in: on || opt.login === undefined, cameras: on || opt.login === undefined ? cameras : [], loaded: true }); push(); }
      settings = structuredClone(next); emit('settings', settings); return settings;
    },
    async screenshot() { await sleep(150); return 'E:\\recordings\\screenshots\\2CAA8E000000_20261229_211502.png'; },
    async start_recording({ mac }) { recs.set(mac, performance.now()); push(); },
    async save_replay({ seconds }) { await sleep(500); return `E:\\recordings\\videos\\Front_porch_last${seconds}s_20261229_211502.mkv`; },
    async stop_recording({ mac }) { recs.delete(mac); push(); await sleep(400); return 'E:\\recordings\\videos\\Front_porch_20261229_211502.mkv'; },
    async refresh() { s.fetching = true; push(); await sleep(800); s.fetching = false; push(); },
    async sign_out() { Object.assign(s, { signed_in: false, email: '', cameras: [], loaded: false }); recs.clear(); push(); },
    async sign_in(login) { window.__login = login; s.exchanging = true; s.auth_error = null; push(); await sleep(400); s.exchanging = false; if (opt.code !== undefined) s.code_from = opt.code; else s.auth_error = 'Invalid User Name or Password'; push(); },
    async submit_code({ code }) { window.__code = code; s.exchanging = true; s.auth_error = null; push(); await sleep(400); s.exchanging = false; if (code === '123456') Object.assign(s, { signed_in: true, code_from: null, cameras, loaded: true }); else s.auth_error = 'Wrong code'; push(); },
    async resend_code() {}, async cancel_code() { s.code_from = null; s.auth_error = null; push(); },
    open_key_page() {},
    open_folder() { throw 'Folder is missing'; },
    open_small() {}, small_showing: () => (opt.small ? JSON.parse(opt.small) : null), close_small() {}, drag_small() {}, fit_small() {},
  };
  window.__mock = { s, push, emit, calls, handlers, live, setSettings: (next) => { settings = next; emit('settings', next); } };
  window.__TAURI__ = { core: { invoke: async (c, a = {}) => { if (c !== 'next_frame' && c !== 'next_live') calls.push([c, a]); if (!api[c]) throw `No fake for ${c}`; return api[c](a); } }, event: { listen: async (e, f) => { (handlers[e] ??= []).push(f); return () => { handlers[e] = handlers[e].filter((h) => h !== f); }; } } };
})();
