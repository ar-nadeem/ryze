// The small window that stays on top, and what the main window does meanwhile.
export default async (t) => {
  const mac = '2CAA8E000000'; const calls = (name) => t.js(`__mock.calls.filter((c) => c[0] === '${name}').map((c) => c[1])`);
  const video = (e) => t.js(`(()=>{const v=document.querySelector('.player video');return v && (${e})})()`);
  const alone = async (showing) => { await t.send('Page.navigate', { url: 'about:blank' }); await t.go(`?small=${encodeURIComponent(JSON.stringify(showing))}#small`).catch(() => {}); };
  // The main window lends live video, and is silent while the small one plays it.
  await t.size(1280, 800); await t.go(); await t.js('localStorage.clear()');
  await t.js(`__mock.setSettings({ audio: { volume: 80, muted: false } })`);
  await t.click('.card:nth-child(1) .cover'); t.check('live plays', await t.until(`document.querySelector('.player')?.dataset.state === 'playing'`, 8000));
  t.check('with sound', await video('!v.muted'));
  await t.hover('.player'); await t.click('[data-do=pip]'); await t.sleep(300);
  const [open] = await calls('open_small');
  t.check('opens the small window', open?.showing.source.Live?.mac === mac && Math.abs(open.ratio - 16 / 9) < 0.01, JSON.stringify(open));
  t.check('never both with sound', await video('v.muted && !v.paused'));
  await t.click('[data-do=pip]'); await t.sleep(200); t.check('the same button closes it', (await calls('close_small')).length === 1);
  await t.key('Escape', 'Escape', 27); await t.sleep(900);
  await t.js(`__mock.emit('small_closed', { showing: ${JSON.stringify(open.showing)}, at: null, back: true })`);
  t.check('back opens the camera, with sound', await t.until(`document.querySelector('.player')?.dataset.state === 'playing' && !document.querySelector('.player video').muted`, 8000));
  // Live, in the small window itself.
  await t.size(480, 270); await alone(open.showing);
  t.check('small: live plays', await t.until(`document.querySelector('.pip .player')?.dataset.state === 'playing'`, 8000));
  await t.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 200, y: 140 }); await t.sleep(2600);
  const shown = () => t.js(`['.pip-corner','.pip-foot'].map((s) => getComputedStyle(document.querySelector(s)).opacity).join()`);
  t.check('small: only the picture', await shown() === '0,0' && await t.js(`getComputedStyle(document.querySelector('.player-bar')).display + getComputedStyle(document.querySelector('.player-labels')).display`) === 'nonenone', await shown()); await t.shot('pip-rest');
  t.check('small: fills the window', await t.js(`(()=>{const r=document.querySelector('.player video').getBoundingClientRect();return r.width===innerWidth&&r.height===innerHeight&&document.documentElement.scrollHeight<=innerHeight})()`));
  await t.hover('.pip-cover'); await t.sleep(400); t.check('small: buttons come with the mouse', await shown() === '1,1'); await t.shot('pip-hover');
  await t.drag([200, 140], [240, 170]); await t.sleep(200); t.check('small: dragging moves the window', (await calls('drag_small')).length === 1);
  t.check('small: a click does nothing', await video('!v.paused'));
  const was = await video('v.muted'); await t.click('.pip-button[data-do=mute]'); await t.sleep(300); t.check('small: sound', await video('v.muted') !== was);
  await t.size(600, 270); await t.sleep(600); const fits = await calls('fit_small'); t.check('small: keeps its shape', fits.at(-1)?.width === 480 && fits.at(-1)?.height === 270, JSON.stringify(fits));
  await t.js(`__mock.live.mime='video/mp4; codecs="hvc9.1"'; __mock.live.cut=true`); t.check('small: single pictures when the video can’t play', await t.until(`document.querySelector('.pip > canvas')?.width === 1280`, 8000)); await t.shot('pip-pictures');
  await t.click('.pip-button[data-do=close]'); await t.sleep(200); t.check('small: close', JSON.stringify(await calls('close_small')) === '[{"at":null,"back":false}]');
  // A file goes on where it was.
  await t.size(480, 270); await alone({ source: { File: { url: 'http://media.localhost/file/v0x1' } }, title: '', at: 3, muted: true });
  t.check('small: a file goes on where it was', await t.until(`(()=>{const v=document.querySelector('.player video');return v && v.currentTime > 3 && !v.paused && v.muted})()`, 8000), await video('v.currentTime'));
  await t.hover('.pip-cover'); await t.sleep(300); await t.shot('pip-file'); await t.click('.pip-button[data-do=play]'); await t.sleep(200); t.check('small: pause', await video('v.paused'));
  await t.click('.pip-button[data-do=back]'); await t.sleep(200); const [end] = await calls('close_small'); t.check('small: back says where', end?.back === true && end.at > 3, JSON.stringify(end));
  await alone({ source: { Sd: { mac, start: 1000000 } }, title: '', at: 1500000, muted: true }); await t.sleep(500);
  t.check('small: an SD card too', JSON.stringify(await calls('open_sd')) === `[{"mac":"${mac}","start":1500000}]`, JSON.stringify(await calls('open_sd')));
};
