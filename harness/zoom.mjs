// Zooming into a camera, and the pictures in the view editor.
export default async (t) => {
  const wheel = async (x, y, deltaY, more = {}) => { await t.send('Input.dispatchMouseEvent', { type: 'mouseWheel', x, y, deltaX: 0, deltaY, ...more }); await t.sleep(260); };
  const video = () => t.js(`(()=>{const p=document.querySelector('.player').getBoundingClientRect(), v=document.querySelector('.player video').getBoundingClientRect();return {scale:v.width/p.width,left:(p.left-v.left)/v.width,top:(p.top-v.top)/v.height,over:v.right>=p.right-1&&v.bottom>=p.bottom-1&&v.left<=p.left+1&&v.top<=p.top+1}})()`);
  const frame = () => t.js(`(()=>{const m=document.querySelector('.player-map-picture')?.getBoundingClientRect(), i=document.querySelector('.player-map-picture i')?.getBoundingClientRect();return i&&{left:(i.left-m.left)/m.width,top:(i.top-m.top)/m.height,size:i.width/m.width}})()`);
  const near = (a, b, by = .02) => Math.abs(a - b) < by;
  const state = () => t.js(`document.querySelector('.player').dataset.state`);
  await t.size(1440, 900); await t.go(); await t.js('localStorage.clear()'); await t.go();

  // The editor is built before the cameras send anything.
  await t.until(`document.querySelector('.card canvas')?.width > 300`, 8000); await t.sleep(1200);
  await t.click('#view-new'); await t.sleep(500);
  const seen = await t.js(`[...document.querySelectorAll('#editor-others .editor-camera')].map((e) => { const c = e.querySelector('canvas'), i = e.querySelector('img'); return !!(c && !c.hidden && c.offsetWidth && c.width > 0 && [...c.getContext('2d').getImageData(0, 0, c.width, c.height).data].some((v, n) => n % 4 < 3 && v > 40)) || !!(i && i.naturalWidth); })`);
  // The mock has no picture at all of the fourth and fifth.
  t.check('the cameras have their pictures at once', JSON.stringify(seen) === '[true,true,true,false,false,true]', JSON.stringify(seen)); await t.shot('z-editor');
  await t.click('#editor-cancel'); await t.sleep(400);

  await t.click('.card:nth-child(1) .cover'); await t.until(`document.querySelector('.player')?.dataset.state === 'playing' && document.querySelector('.player video').currentTime > .3`, 8000); await t.sleep(600);
  const p = await t.js(`(()=>{const r=document.querySelector('.player').getBoundingClientRect();return [r.x,r.y,r.width,r.height]})()`); const at = (x, y) => [p[0] + p[2] * x, p[1] + p[3] * y];
  t.check('no map at first', !await frame());
  await wheel(...at(.75, .25), 100); t.check('not smaller than whole', near((await video()).scale, 1));
  for (let i = 0; i < 4; i++) await wheel(...at(.75, .25), -100);
  let v = await video(), f = await frame();
  t.check('the wheel zooms in', near(v.scale, 2 ** (4 / 3), .05), JSON.stringify(v));
  t.check('where the mouse is', near(v.left + .75 / v.scale, .75) && near(v.top + .25 / v.scale, .25));
  t.check('the map shows the same part', near(f.left, v.left) && near(f.top, v.top) && near(f.size, 1 / v.scale), JSON.stringify(f));
  t.check('the map has a picture', await t.js(`document.querySelector('.player-map canvas').width === 320`));
  await t.shot('z-map');
  await t.drag(at(.4, .4), at(.6, .5)); await t.sleep(250); const w = await video();
  t.check('dragging moves it along', near(w.left, v.left - .2 / v.scale) && near(w.top, Math.max(0, v.top - .1 / v.scale)), JSON.stringify(w));
  t.check('and does not pause', await state() === 'playing');
  for (let i = 0; i < 2; i++) await t.drag(at(.2, .3), at(.95, .8)); await t.sleep(250); t.check('stops at the edge', (await video()).over && near((await video()).left, 0));
  const m = await t.js(`(()=>{const r=document.querySelector('.player-map-picture').getBoundingClientRect();return [r.x,r.y,r.width,r.height]})()`);
  await t.press(m[0] + m[2] * .6, m[1] + m[3] * .6); await t.sleep(300); v = await video();
  t.check('a click in the map goes there', near(v.left + .5 / v.scale, .6) && near(v.top + .5 / v.scale, .6), JSON.stringify(v));
  t.check('without pausing', await state() === 'playing');
  await t.press(...at(.3, .5)); await t.sleep(300); t.check('a plain click still pauses', await state() === 'paused'); await t.press(...at(.3, .5)); await t.sleep(400);
  for (let i = 0; i < 14; i++) await wheel(...at(.5, .5), -100); t.check('up to eight times', near((await video()).scale, 8, .05)); await t.shot('z-close');
  await t.click('.player-map-out'); await t.sleep(400); t.check('the button shows all of it', near((await video()).scale, 1) && !await frame());
  await t.js(`document.activeElement.blur()`); await t.key('+'); await t.sleep(300); t.check('plus zooms', near((await video()).scale, 1.5)); await t.key('-'); await t.sleep(300); t.check('minus zooms out', near((await video()).scale, 1));
  await t.key('+'); await t.sleep(300); await t.key('0'); await t.sleep(300); t.check('0 shows all of it', !await frame());
  for (let i = 0; i < 3; i++) await wheel(...at(.5, .5), -100);
  await t.key('f'); await t.sleep(600); v = await video(); t.check('stays in full screen', near(v.scale, 2, .05) && v.over); await t.shot('z-full'); await t.key('f'); await t.sleep(600);
  t.check('the picture behind goes along', await t.js(`getComputedStyle(document.getElementById('d-canvas')).transform === getComputedStyle(document.querySelector('.player video')).transform`));
  await t.key('Escape', 'Escape', 27); await t.sleep(800); await t.click('.card:nth-child(2) .cover'); await t.sleep(1500); t.check('another camera starts whole', !await frame() && near((await video()).scale, 1));
  await t.size(820, 560); await t.sleep(500); const q = await t.at('.player'); for (let i = 0; i < 3; i++) await wheel(...q, -100); await t.hover('.player-labels'); await t.sleep(500); await t.shot('z-small');
  t.check('the map clears the buttons', await t.js(`document.querySelector('.player-map').getBoundingClientRect().bottom <= document.querySelector('.player-row').getBoundingClientRect().top`));
};
