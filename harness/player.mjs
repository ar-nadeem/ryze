export default async (t) => {
  const v = (e) => t.js(`(()=>{const v=document.querySelector('.player video');return ${e}})()`);
  const state = () => t.js(`document.querySelector('.player')?.dataset.state`);
  const until = async (name, test, ms = 6000) => { const t0 = Date.now(); let ok; while (!(ok = await test()) && Date.now() - t0 < ms) await t.sleep(100); t.check(name, !!ok, `${Date.now() - t0} ms`); return ok; };
  await t.size(1440, 900); await t.go(); await t.js('localStorage.clear()'); await t.go(); await t.sleep(700);
  await t.click('.card:nth-child(1) .cover');
  await until('live video plays', async () => (await state()) === 'playing' && (await v('v.currentTime')) > 0.3);
  t.check('highest picture', await v('v.videoWidth') === 1280); t.check('muted by default, with sound', await v('v.muted && v.webkitAudioDecodedByteCount > 0'));
  await t.sleep(2000); const behind = await v('v.buffered.end(v.buffered.length-1)-v.currentTime'); t.check('close to live', behind < 1.5, behind.toFixed(2) + ' s');
  await t.hover('.player'); await t.sleep(400); await t.shot('p-live');
  // A pile-up: catches up by playing faster, then jumps.
  await t.js(`for (const o of __mock.live.open.values()) o.begun -= 2500`); await t.sleep(700); t.check('plays faster when late', await v('v.playbackRate') > 1, await v('v.playbackRate'));
  await t.js(`for (const o of __mock.live.open.values()) o.begun -= 8000`); await until('jumps when far behind, over a change of size', async () => (await v('v.buffered.end(v.buffered.length-1)-v.currentTime')) < 1.5 && (await v('v.videoWidth')) === 640);
  t.check('normal speed again', await v('v.playbackRate') === 1);
  await t.click('[data-do=play]'); await t.sleep(300); t.check('pause', await v('v.paused') && await state() === 'paused'); await t.click('[data-do=play]'); await until('play', async () => (await state()) === 'playing');
  await t.click('[data-do=mute]'); await t.sleep(300); t.check('sound on is saved per camera', await v('!v.muted') && await t.js(`__mock.calls.filter(c=>c[0]==='set_settings').at(-1)[1].settings.audio.by_camera['2CAA8E000000'].muted === false`));
  await t.key('m'); await t.sleep(300); t.check('M mutes', await v('v.muted')); await t.key('m'); await t.sleep(300);
  await t.click('.player-word'); await t.sleep(300); await t.shot('p-menu'); await t.click('.player-choices button:nth-child(2)'); await t.sleep(300);
  t.check('resolution is saved per camera', await t.js(`__mock.calls.filter(c=>c[0]==='set_settings').at(-1)[1].settings.video.quality_by_camera['2CAA8E000000']`) === 'balanced');
  const [x, y] = await t.at('.player-talk'); const mouse = (type) => t.send('Input.dispatchMouseEvent', { type, x, y, button: 'left', clickCount: 1 });
  await mouse('mousePressed'); await t.sleep(500); t.check('talking', await t.js(`document.querySelector('.player-talk').classList.contains('on') && getComputedStyle(document.querySelector('.player-talk')).getPropertyValue('--level') > 0`)); t.check('silent while talking', await v('v.muted')); await t.shot('p-talk');
  await mouse('mouseReleased'); await t.sleep(300); t.check('released', await t.js(`__mock.calls.some(c=>c[0]==='stop_talk') && !document.querySelector('.player-talk').classList.contains('on')`)); t.check('sound back', await v('!v.muted'));
  await t.js(`__mock.live.talkError='This camera can’t do that yet'`); await mouse('mousePressed'); await t.sleep(400); await mouse('mouseReleased'); await t.sleep(200); t.check('talk error shown', await t.js(`[...document.querySelectorAll('.toast.error')].some(e=>e.textContent.includes('can’t do that yet'))`));
  await t.js(`__mock.live.cut=true`); await t.sleep(400); await until('opens again after an error', async () => (await state()) === 'playing' && (await t.js(`__mock.live.open.size`)) === 1 && (await t.js(`__mock.live.log.filter(l=>l[0]==='open').length`)) === 2);
  await t.click('[data-do=full]'); await t.sleep(600); t.check('full screen', await t.js(`document.fullscreenElement?.id`) === 'screen'); await t.hover('.player'); await t.sleep(400); await t.shot('p-full');
  await t.key('f'); await t.sleep(500); t.check('F leaves full screen', await t.js(`!document.fullscreenElement`));
  await t.js(`__mock.setSettings({ video: { show_stats: true, overlay_time: true, overlay_name: true }, network: { max_backoff_seconds: 1 } })`); await t.sleep(2300); t.check('frame information', /\d+ × \d+.*fps.*Mbit/.test(await t.js(`document.querySelector('.player-stats')?.textContent`)), await t.js(`document.querySelector('.player-stats')?.textContent`)); await t.shot('p-stats');
  await t.js(`__mock.live.refuse='The camera did not answer'; __mock.live.cut=true`); await until('says what is wrong', async () => (await state()) === 'failed', 9000); await t.sleep(300); await t.shot('p-failed');
  await t.js(`__mock.live.refuse=null`); await t.click('.player-problem button'); await until('try again', async () => (await state()) === 'playing');
  await t.js(`__mock.live.mime='video/mp4; codecs="hvc9.1"'; __mock.live.cut=true`); await until('falls back to pictures', () => t.js(`__mock.calls.some(c=>c[0]==='set_focus'&&c[1].mac==='2CAA8E000000') && document.getElementById('d-canvas').width===1280`)); await t.sleep(300); await t.shot('p-pictures');
  await t.js(`__mock.live.mime=null`); await t.key('Escape', 'Escape', 27); await t.sleep(700); t.check('leaving closes the camera', await t.js(`__mock.live.open.size`) === 0 && await t.js(`__mock.calls.filter(c=>c[0]==='set_focus').at(-1)[1].mac`) === null);
  // Through the memory limit: trims what was seen.
  await t.click('.card:nth-child(2) .cover'); await until('another camera', async () => (await state()) === 'playing'); await t.js(`for (const o of __mock.live.open.values()) o.begun -= 36000`); await t.sleep(1500); t.check('old video is forgotten', await v('v.buffered.start(0)') > 5, await v('v.buffered.start(0)'));
};
