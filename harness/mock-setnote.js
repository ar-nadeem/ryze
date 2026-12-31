// Stand-in for the Rust side, used only by this test page.
(() => {
  const names = [['Front porch','WYZE_CAKP2JFUS'],['Driveway','HL_CAM4'],['Back garden gate and shed','WYZEC1-JZ'],['Garage','HL_CAM3P'],['Nursery','WYZECP1_JEF'],['Side alley','WVOD1']];
  const opt = Object.fromEntries(new URLSearchParams(location.search));
  const n = Number(opt.n ?? 6);
  const cameras = names.slice(0, n).map(([name, model], i) => ({ mac: `2CAA8E0000${i}${i}`, name, model, firmware: `4.36.13.${i}`, ip: `192.168.1.${20 + i}`, online: i !== 4, streamable: i !== 4 }));
  const s = { signed_in: opt.login === undefined, email: 'sam@example.com', exchanging: false, auth_error: null, cameras: opt.loading !== undefined ? [] : cameras, loaded: opt.loading === undefined, fetching: opt.loading !== undefined, fetch_error: null, offline: false, offline_ready: opt.ready !== undefined };
  const recs = new Map(); let rev = 0;
  const handlers = {}; const emit = (e, payload) => (handlers[e] ?? []).forEach((f) => f({ payload: structuredClone(payload) }));
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  let recStart = 0; const calls = [];
  const snap = () => ({ ...s, rev: ++rev, recordings: [...recs].map(([mac, t]) => ({ mac, elapsed_ms: performance.now() - t })) });
  const push = () => emit('state', snap());
  const now = Date.now();
  // ?fail=a,b makes commands fail, ?slow=a,b makes them take 4 s; __mock.fail and __mock.slow change that later.
  const names2 = (text) => new Set((text ?? '').split(',').filter(Boolean));
  const fail = names2(opt.fail), slow = names2(opt.slow);
  const defaults = () => ({
    appearance: { theme: 'dark', accent: 'lamp', reduce_motion: false },
    video: { quality: 'highest', quality_by_camera: {}, overlay_name: true, overlay_time: false, show_stats: false },
    audio: { volume: 80, muted: true, speaker_id: '', mic_id: '', by_camera: {} },
    recording: { folder: '', replay: true, max_minutes: 0 }, storage: { limit_gb: 0, keep_days: 0 },
    notifications: { enabled: true, sound: true, dnd: { on: false, from: '22:00', to: '07:00' }, offline: true, online: false, motion: true, person: true, sound_event: false, alarm: true, recording_failed: true, connection_failed: true, muted_cameras: [] },
    network: { stall_seconds: 10, max_backoff_seconds: 60, offline: false }, performance: { grid_fps: 10, pause_when_hidden: true },
    startup: { launch_at_login: false, start_minimized: false, close_to_tray: false, minimize_to_tray: false, restore_view: true, look_for_updates: true, welcomed: true }, rooms: {},
  });
  const kept = sessionStorage.getItem('mock-settings');
  let settings = kept ? JSON.parse(kept) : defaults();
  const hour = 3600e3;
  const note = (id, hoursAgo, kind, i, title, body, read) => ({ id, ts: now - hoursAgo * hour, kind, mac: i < 0 ? '' : i > 5 ? '2CAA8E009999' : cameras[i]?.mac ?? '', camera: i < 0 ? '' : i > 5 ? 'Old attic' : names[i][0], title, body, read });
  let notes = opt.notes === 'none' ? [] : [
    note('n1', 0.02, 'person', 0, 'Person at Front porch', '', false),
    note('n2', 0.4, 'connection_failed', 3, 'Garage has no video', 'The camera is online, but it didn’t answer for 30 seconds. The app keeps trying.', false),
    note('n3', 0.9, 'motion', 1, 'Motion at Driveway', '', false),
    note('n4', 26, 'offline', 4, 'Nursery went offline', 'Check its power and Wi-Fi.', true),
    note('n5', 27, 'alarm', 2, 'Smoke alarm heard at Back garden gate and shed', 'Listen to the event to be sure.', true),
    note('n6', 28, 'recording_failed', -1, 'A recording stopped', 'The disk is full.', true),
    note('n7', 74, 'online', 5, 'Side alley is back online', '', true),
    note('n8', 75, 'sound', 6, 'Sound at Old attic', '', true),
    ...Array.from({ length: Number(opt.many ?? 0) }, (_, i) => note(`m${i}`, 80 + i * 3, i % 2 ? 'motion' : 'person', i % 6, `${i % 2 ? 'Motion' : 'Person'} at ${names[i % 6][0]}`, '', true)),
  ];
  let muted = null;
  const GB = 2 ** 30;
  const files = [[0.1, 0.4], [3, 1.2], [20, 2.5], [45, 3], [200, 1.1]].map(([days, gb], i) => ({ id: `f${i}`, kind: 'video', mac: cameras[0]?.mac ?? '', camera: 'Front porch', ts: now - days * 24 * hour, seconds: 60, bytes: gb * GB, name: `Front_porch_${i}.mkv`, width: 1920, height: 1080, source: 'recording' }));
  const api = {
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
    get_settings: () => settings,
    // Like the real one: refuses offline mode while no camera details are saved.
    async set_settings({ settings: next }) {
      await sleep(80);
      const on = next.network.offline;
      if (on && !s.signed_in && !s.offline_ready) { emit('settings', settings); throw 'Sign in once first, so the app can learn how to reach your cameras'; }
      if (on !== s.offline) { Object.assign(s, { offline: on, signed_in: on || opt.login === undefined, cameras: on || opt.login === undefined ? cameras : [], loaded: true }); push(); }
      settings = structuredClone(next); sessionStorage.setItem('mock-settings', JSON.stringify(settings)); emit('settings', settings); return settings;
    },
    async screenshot() { await sleep(150); return 'E:\\recordings\\screenshots\\2CAA8E000000_20261229_211502.png'; },
    async start_recording({ mac }) { recs.set(mac, performance.now()); push(); },
    async save_replay({ seconds }) { await sleep(500); return `E:\\recordings\\videos\\Front_porch_last${seconds}s_20261229_211502.mkv`; },
    async stop_recording({ mac }) { recs.delete(mac); push(); await sleep(400); return 'E:\\recordings\\videos\\Front_porch_20261229_211502.mkv'; },
    async refresh() { s.fetching = true; push(); await sleep(800); s.fetching = false; push(); },
    async sign_out() { Object.assign(s, { signed_in: false, email: '', cameras: [], loaded: false }); recs.clear(); push(); },
    async sign_in(login) { window.__login = login; s.exchanging = true; s.auth_error = null; push(); await sleep(400); s.exchanging = false; s.auth_error = 'Invalid User Name or Password'; push(); },
    open_key_page() {},
    open_folder() { throw 'Folder is missing'; },
    update_status: () => ({ step: 'idle', version: '', notes: '', percent: null, problem: '' }), check_update: () => ({ step: 'newest', version: '', notes: '', percent: null, problem: '' }),
    app_info: () => ({ version: '1.0.0', webview: '143.0.3650.96', data_folder: 'C:\\Users\\Sam\\AppData\\Roaming\\Ryze', recordings_folder: 'E:\\recordings' }),
    async pick_folder() { await sleep(300); return opt.pick === 'cancel' ? null : 'D:\\Cameras\\A rather long folder name for all of the recordings\\2026'; },
    stats: () => ({ cpu_percent: 12.4, memory_mb: 486, disk_free_gb: 212.4, library_bytes: 8.2 * GB, streams: cameras.map((c, i) => ({ mac: c.mac, state: i < 3 ? 'live' : i === 3 ? 'retrying' : 'offline', fps: 15, kbps: i < 3 ? 1400 : 0, width: 1920, height: 1080, frame_age_ms: 60, reconnects: 0, retry_in_ms: null, uptime_ms: 1e6, last_error: null })) }),
    async diagnose({ mac }) { await sleep(400); if (mac.endsWith('22')) throw 'The camera didn’t answer';
      const bad = mac.endsWith('33'); return [{ label: 'Known to your account', ok: true, detail: 'Found, firmware 4.36.13.1' }, { label: 'On your network', ok: true, detail: 'Answers at 192.168.1.23 in 4 ms' }, { label: 'Video', ok: !bad, detail: bad ? 'Connected, but no picture arrived within 10 seconds' : '1920 × 1080, 15 frames per second' }, { label: 'SD card', ok: null, detail: 'This model has none' }]; },
    async library() { await sleep(150); return files; },
    async notifications() { await sleep(100); return structuredClone(notes); },
    async clear_notifications() { await sleep(100); notes = []; }, async mark_notifications_read({ ids }) { await sleep(100); notes.forEach((n) => (n.read ||= !ids || ids.includes(n.id))); },
    muted_until: () => muted, mute_notifications({ minutes }) { muted = minutes ? Date.now() + minutes * 60e3 : null; emit('muted', { until: muted }); return muted; },
    audio_devices: () => ({ microphones: opt.mic === 'none' ? [] : [{ id: 'mic-1', name: 'Headset (Jabra Evolve2 65 with a long name)' }, { id: 'mic-2', name: 'Microphone Array' }], speakers: [] }),
  };
  window.__mock = { setSettings: (next) => { settings = { ...settings, ...next }; emit('settings', settings); }, fail, slow, settings: () => settings, s, push, emit, calls, handlers };
  window.__TAURI__ = { core: { invoke: async (c, a = {}) => { if (c !== 'next_frame') calls.push([c, a]); if (slow.has(c)) await sleep(4000); if (fail.has(c)) throw `The app couldn’t do that just now (${c})`; return api[c](a); } }, event: { listen: async (e, f) => { (handlers[e] ??= []).push(f); return () => { handlers[e] = handlers[e].filter((h) => h !== f); }; } } };
})();
