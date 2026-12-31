const F = '2CAA8E000000', by = (i) => `2CAA8E0000${i}${i}`;
export default async (t) => {
  const calls = (n) => t.js(`__mock.calls.filter((c) => c[0] === '${n}').map((c) => c[1])`);
  const pick = (mac) => t.js(`(()=>{const s=document.querySelector('.sdcard-choose select');s.value='${mac}';s.dispatchEvent(new Event('change',{bubbles:true}))})()`);
  const ready = () => t.until(`document.querySelector('#sdcard-track') && document.querySelector('#sdcard-play, .sdcard .player')`);
  const open = async (q = '') => { await t.go(q); await t.sleep(300); await t.click('[data-screen=sdcard]'); };
  const clock = () => t.text('#sdcard-clock');
  const secs = (s) => { const [, h, m, x, p] = s.match(/(\d+):(\d+):(\d+)\s*(\w+)/); return ((h % 12) + (p === 'PM' ? 12 : 0)) * 3600 + m * 60 + +x; };
  await t.size(1280, 800); await open();
  t.check('says it is asking', await t.until(`document.querySelector('.sdcard-wait')?.innerText.includes('Asking Front porch')`));
  t.check('timeline shows', await ready()); await t.sleep(500);
  const asked = (await calls('sd_recordings'))[0];
  t.check('asks from midnight to now', new Date(asked.from).getHours() === 0 && asked.to - asked.from > 21 * 3600e3 && asked.to - asked.from < 22 * 3600e3);
  t.check('stretches', await t.js(`document.querySelectorAll('.sdcard-strip .sdcard-recorded i').length`) === 12);
  t.check('nothing plays by itself', (await calls('open_sd')).length === 0);
  t.check('says saving takes time before anything is marked', (await t.text('#sdcard-part')).match(/saving takes as long as the part lasts/));
  t.check('save is off without a part', await t.js(`document.querySelector('#sdcard-save').disabled`));
  // Click plays.
  const box = await t.js(`(()=>{const r=document.querySelector('#sdcard-track').getBoundingClientRect();return [r.x,r.y+40,r.width]})()`);
  const click = async (hour) => { const x = box[0] + box[2] * hour / 24; for (const k of ['mouseMoved', 'mousePressed', 'mouseReleased']) await t.mouse(k, x, box[1]); };
  await click(9); t.check('click plays there', await t.until(`document.querySelector('.sdcard .player')?.dataset.state === 'playing'`));
  let at = (await calls('open_sd'))[0]; t.check('from the right moment', Math.abs(at.start - asked.from - 9 * 3600e3) < 120e3 && Number.isInteger(at.start) && at.mac === F, JSON.stringify(at));
  await t.sleep(1500); const a = secs(await clock()); await t.sleep(1500); const b = secs(await clock());
  t.check('clock follows the video', b > a && b - a < 4 && Math.abs(a - 9 * 3600) < 130, `${a} ${b}`);
  await click(5.65); await t.sleep(500);
  t.check('a click in a gap goes to the next recording', (await calls('open_sd')).at(-1).start === asked.from + 345 * 60e3 && (await t.text('.sdcard-under p')).includes('Nothing was recorded at'), await t.text('.sdcard-under p'));
  t.check('the player before is closed', await t.until(`__mock.calls.filter((c)=>c[0]==='close_live').length === 1`));
  // Drag: one opening, at the end of it.
  const n = (await calls('open_sd')).length; await t.mouse('mouseMoved', box[0] + 400, box[1]); await t.mouse('mousePressed', box[0] + 400, box[1]); for (let i = 1; i < 8; i++) await t.mouse('mouseMoved', box[0] + 400 + i * 10, box[1], { buttons: 1 });
  t.check('dragging opens nothing yet', (await calls('open_sd')).length === n); await t.mouse('mouseReleased', box[0] + 470, box[1]); await t.sleep(400);
  t.check('letting go plays once', (await calls('open_sd')).length === n + 1);
  // Keyboard.
  await t.until(`document.querySelector('.sdcard .player')?.dataset.state === 'playing'`); await t.sleep(700);
  const k = (await calls('open_sd')).length, before = secs(await clock());
  for (let i = 0; i < 4; i++) { await t.keys('ArrowRight', 'ArrowRight', 39); await t.sleep(80); }
  const after = secs(await clock()); t.check('arrows move by 10 seconds each', after - before >= 40 && after - before <= 42, `${after - before}`);
  await t.sleep(900); t.check('and the camera is asked once', (await calls('open_sd')).length === k + 1, `${(await calls('open_sd')).length - k}`);
  await t.keys('ArrowLeft', 'ArrowLeft', 37, 8); await t.sleep(50); t.check('shift moves by a minute', Math.abs(secs(await clock()) - after + 60) < 4);
  await t.until(`document.querySelector('.sdcard .player')?.dataset.state === 'playing'`); await t.sleep(900);
  await t.keys(' ', 'Space', 32); t.check('space pauses', await t.until(`document.querySelector('.sdcard .player')?.dataset.state === 'paused'`));
  await t.keys(' ', 'Space', 32); t.check('space plays on', await t.until(`document.querySelector('.sdcard .player')?.dataset.state === 'playing'`));
  await t.keys('PageUp', 'PageUp', 33); await t.sleep(700); t.check('page up goes to the start of a recording', [331, 345, 360, 431, 450, 702].map((m) => asked.from + m * 60e3).includes((await calls('open_sd')).at(-1).start));
  await t.keys('+', 'Equal', 187); t.check('plus zooms', await t.text('.sdcard-zoom output') === '12 h', await t.text('.sdcard-zoom output'));
  await t.keys('0', 'Digit0', 48); t.check('zero shows the whole day', await t.text('.sdcard-zoom output') === '24 h');
  t.check('spoken for screen readers', /\d+:\d+/.test(await t.js(`document.querySelector('#sdcard-track').getAttribute('aria-valuetext')`)));
  // Mark and save.
  await t.until(`document.querySelector('.sdcard .player')?.dataset.state === 'playing'`); await t.keys('i', 'KeyI', 73); await t.keys('ArrowRight', 'ArrowRight', 39, 8); await t.keys('o', 'KeyO', 79); await t.sleep(200);
  t.check('the length is told before saving', /Saving takes about (1 min|59 s|1 min 1 s)/.test(await t.text('#sdcard-part')), await t.text('#sdcard-part'));
  const edge = await t.at('.sdcard-edge.end'); await t.mouse('mouseMoved', ...edge); await t.mouse('mousePressed', ...edge); await t.mouse('mouseMoved', edge[0] + 40, edge[1], { buttons: 1 }); await t.mouse('mouseReleased', edge[0] + 40, edge[1]); await t.sleep(150);
  t.check('an end can be dragged', /Saving takes about \d+ min|is recorded/.test(await t.text('#sdcard-part')) && !(await t.text('#sdcard-part')).includes('about 1 min,'), await t.text('#sdcard-part'));
  await t.click('#sdcard-save'); await t.sleep(400); const saved = (await calls('save_sd'))[0];
  t.check('saves whole milliseconds', Number.isInteger(saved.start) && Number.isInteger(saved.end) && saved.end - saved.start > 60e3, JSON.stringify(saved));
  t.check('playback made way', await t.js(`!document.querySelector('.sdcard .player')`) && /saving/i.test(await t.text('.sdcard-wait')));
  t.check('progress', await t.until(`Number(document.querySelector('.sdcard-progress')?.getAttribute('aria-valuenow')) > 0`, 15000));
  t.check('says how long it still takes', await t.until(`/about .+ left/.test(document.querySelector('[data-step=running]')?.innerText)`), await t.text('.sdcard-jobs'));
  t.check('badge', await t.text('[data-screen=sdcard] .ui-badge') === '1');
  // A second one waits for the first.
  await t.keys('i', 'KeyI', 73); await t.keys('ArrowRight', 'ArrowRight', 39, 8); await t.keys('o', 'KeyO', 79); await t.sleep(100); await t.click('#sdcard-save'); await t.sleep(400);
  t.check('a second part of the same camera waits', (await calls('save_sd')).length === 1 && await t.js(`document.querySelectorAll('.sdcard-job').length`) === 2 && (await t.text('.sdcard-jobs')).includes('Waiting'));
  await t.js(`document.querySelector('[data-step=running] [data-do=cancel]').click()`);
  t.check('cancel', await t.until(`document.querySelector('.sdcard-job[data-step=cancelled]')`) && (await calls('cancel_sd')).length === 1);
  t.check('then the next one starts', await t.until(`__mock.calls.filter((c)=>c[0]==='save_sd').length === 2`));
  t.check('done', await t.until(`document.querySelector('.sdcard-job[data-step=done]')`, 30000), `${await t.text('.sdcard-jobs')} ${JSON.stringify(await calls('save_sd'))}`); await t.shot('t-sd-jobs');
  await t.js(`document.querySelector('.sdcard-job[data-step=done] [data-do=show]').click()`); await t.sleep(700);
  t.check('leads to the library or its folder', await t.js(`__mock.calls.some((c)=>c[0]==='open_folder' || c[0]==='library')`));
  t.check('can play again', await t.js(`!!document.querySelector('#sdcard-play') || !document.querySelector('.sdcard')`));
  // Failures.
  await open(); await ready(); await t.sleep(300); await t.js(`__mock.x.sd.fail.save = 'The camera is busy'`); await t.keys('ArrowLeft', 'ArrowLeft', 37, 8); await t.keys('i', 'KeyI', 73); await t.keys('ArrowRight', 'ArrowRight', 39); await t.keys('o', 'KeyO', 79); await t.sleep(100); await t.click('#sdcard-save');
  t.check('a failed save says why', await t.until(`document.querySelector('[data-step=failed]')?.innerText.includes('The camera is busy')`));
  await t.js(`__mock.x.sd.fail = { midway: 'The connection to the camera was lost' }; document.querySelector('[data-do=again]').click()`); await t.sleep(200); await t.click('#nav-all');
  t.check('failure while elsewhere becomes a toast', await t.until(`document.querySelector('.toast.error')?.innerText.includes('connection to the camera')`), `${await t.text('#toasts')} | ${await t.js('JSON.stringify(__mock.calls.slice(-6))')} | ${await t.text('.titles')}`);
  await t.click('[data-screen=sdcard]'); await ready(); await t.sleep(500); t.check('the list lasts', await t.js(`document.querySelectorAll('.sdcard-job').length`) === 1);
  await t.js(`__mock.x.sd.fail = { open: 'The camera is busy: another viewer is playing its SD card' }`); await t.click('#sdcard-play');
  t.check('playback error is shown with a way out', await t.until(`document.querySelector('.player-problem')?.innerText.includes('another viewer')`, 9000)); await t.js(`__mock.x.sd.fail = {}`);
  for (const [i, title] of [[1, 'No SD card'], [2, 'The camera is busy'], [3, 'Nothing recorded today'], [4, 'Nursery is offline']]) { await pick(by(i)); t.check(title, await t.until(`document.querySelector('.sdcard .empty h2')?.innerText === ${JSON.stringify(title)}`), await t.text('.sdcard .empty')); await t.sleep(400); await t.shot(`t-sd-state-${i}`); }
  t.check('an offline camera isn’t asked', !(await calls('sd_recordings')).some((c) => c.mac === by(4)));
  await t.click('#sdcard-insist'); t.check('unless told to', await ready() && (await calls('sd_recordings')).some((c) => c.mac === by(4)));
  await pick(F); await ready(); await t.click('#sdcard-before'); t.check('a quiet day', await t.until(`document.querySelector('.sdcard .empty h2')?.innerText === 'Nothing recorded yesterday'`));
  await t.click('#sdcard-latest'); t.check('leads to the newest', await ready() && await t.js(`document.querySelector('.sdcard-day input').value`) === '2026-12-29');
  await t.js(`(()=>{const s=document.querySelector('.sdcard-day input');s.value='2026-12-26';s.dispatchEvent(new Event('change',{bubbles:true}))})()`); await t.sleep(200); await ready();
  t.check('another day, up to midnight', await t.until(`(()=>{const c=__mock.calls.findLast((c)=>c[0]==='sd_recordings')[1];return new Date(c.from).getDate()===26 && c.to-c.from===24*3600e3})()`));
  const asks = (await calls('sd_recordings')).length; await t.click('#sdcard-after'); await t.sleep(900); await t.click('#sdcard-before'); await t.sleep(500); t.check('a day that is over is asked for once', (await calls('sd_recordings')).length === asks + 1);
  // Over 160 short parts a day, and one that never ends.
  await open(); await ready(); await pick(by(5)); await t.until(`document.querySelectorAll('.sdcard-strip .sdcard-recorded i').length > 100`); await t.sleep(400);
  const parts = await t.js(`document.querySelectorAll('.sdcard-strip .sdcard-recorded i').length`); await t.shot('t-sd-many');
  t.check('many short parts', parts > 140, `${parts}`);
  const bar = await t.js(`(()=>{const r=document.querySelectorAll('.sdcard-strip .sdcard-recorded i')[60].getBoundingClientRect();return [r.x+r.width/2+1,r.y+20]})()`);
  for (const k of ['mouseMoved', 'mousePressed', 'mouseReleased']) await t.mouse(k, ...bar); await t.sleep(500);
  const hit = (await calls('open_sd')).at(-1), want = (await t.js(`__mock.midnight(Date.now())`)) + (60 * 8.5 + 2) * 60e3;
  t.check('a click on a short part plays that part', hit.start >= want && hit.start < want + 60e3, `${(hit.start - want) / 1000}`);
  await t.size(820, 560); await t.sleep(300); await t.shot('t-sd-many-820'); await t.size(1280, 800);
  await open('?nonstop=1'); await ready(); await pick(by(5)); await t.sleep(300); await ready(); t.check('a nonstop day is one part', await t.until(`document.querySelectorAll('.sdcard-strip .sdcard-recorded i').length === 1`)); await t.shot('t-sd-nonstop');
  // Offline mode, slow camera, no cameras.
  await t.js(`__mock.s.offline = true; __mock.push()`); await t.sleep(300); t.check('works offline', await t.js(`!!document.querySelector('#sdcard-track')`));
  await open('?slow=9500'); t.check('slow is explained', await t.until(`document.querySelector('.sdcard-wait')?.innerText.includes('Still waiting')`, 12000));
  await open('?n=0'); await t.sleep(400); t.check('no cameras', await t.text('.sdcard .empty h2') === 'No cameras yet');
};
