// Making, changing and deleting views.
export default async (t) => {
  const names = () => t.js(`[...document.querySelectorAll('.card .plate b')].map(b=>b.textContent)`);
  const tiles = () => t.js(`[...document.querySelectorAll('#tiles .tile > span')].map(b=>b.textContent)`);
  const rows = (list) => t.js(`[...document.querySelectorAll('#editor-${list} .editor-camera > span')].map(b=>b.textContent)`);
  const same = (name, got, want) => t.check(name, JSON.stringify(got) === JSON.stringify(want), JSON.stringify(got));
  const row = (name) => t.js(`(()=>{const r=[...document.querySelectorAll('.editor-camera')].find(e=>e.querySelector('span').textContent===${JSON.stringify(name)});r.scrollIntoView({block:'nearest'});const b=r.getBoundingClientRect();return [b.x+b.width/3,b.y+b.height/2]})()`);
  const tile = (n) => t.at(`#tiles .tile:nth-child(${n})`);
  const add = async (name) => { await t.press(...await row(name)); await t.sleep(80); };
  const drag = async (a, b) => { await t.drag(a, b); await t.sleep(200); };
  await t.size(1440, 900); await t.go(); await t.js('localStorage.clear()'); await t.go(); await t.sleep(800);
  await t.click('#view-new'); await t.sleep(600);
  same('starts empty', await tiles(), ['Empty', 'Empty', 'Empty', 'Empty']); await t.shot('n-editor-empty');
  t.check('nothing to save', await t.js(`document.getElementById('editor-save').disabled`));

  // Clicking fills the tiles in turn.
  for (const n of ['Back garden gate and shed', 'Front porch', 'Driveway', 'Side alley']) await add(n);
  same('clicks fill the tiles', await tiles(), ['Back garden gate and shed', 'Front porch', 'Driveway', 'Side alley']);
  same('others are listed', await rows('others'), ['Garage', 'Nursery']);
  t.check('no line, no pins', await t.js(`document.getElementById('editor-line').hidden && !document.querySelector('.editor-pin')`));
  // Dragging swaps, replaces and takes out.
  await drag(await tile(1), await tile(4));
  same('tiles swap', await tiles(), ['Side alley', 'Front porch', 'Driveway', 'Back garden gate and shed']);
  t.check('a drag is no click', !await t.js(`!!document.querySelector('.held')`));
  await drag(await row('Garage'), await tile(2));
  same('one from outside replaces', await tiles(), ['Side alley', 'Garage', 'Driveway', 'Back garden gate and shed']);
  await drag(await tile(2), await t.at('#editor-others h3'));
  same('dragged out', await tiles(), ['Side alley', 'Driveway', 'Back garden gate and shed', 'Empty']);
  await drag(await tile(1), [5, 5]);
  same('dropped nowhere, nothing happens', await tiles(), ['Side alley', 'Driveway', 'Back garden gate and shed', 'Empty']);
  // Two clicks do the same.
  await t.press(...await tile(4)); await t.sleep(80); t.check('says what is picked', (await t.text('#editor-hint')).startsWith('Tile 4 is picked'));
  await add('Front porch');
  await t.press(...await tile(1)); await t.press(...await tile(3)); await t.sleep(80);
  same('two clicks swap', await tiles(), ['Back garden gate and shed', 'Driveway', 'Side alley', 'Front porch']);
  // Halfway through a drag.
  const [a, b] = [await tile(3), await tile(2)]; const m = (type, [x, y], buttons) => t.send('Input.dispatchMouseEvent', { type, x, y, button: 'left', buttons, clickCount: 1 });
  await m('mousePressed', a, 1); await m('mouseMoved', [a[0] + 20, a[1]], 1); await m('mouseMoved', b, 1); await t.sleep(250);
  t.check('shows what is dragged', await t.js(`!document.querySelector('.editor-ghost').hidden && document.querySelectorAll('.tile.over').length === 1`)); await t.shot('n-editor-drag');
  const g = await t.at('.editor-ghost'); t.check('under the pointer', Math.hypot(g[0] - b[0], g[1] - b[1]) < 3, [g, b]);
  await t.key('Escape', 'Escape', 27); await m('mouseReleased', b, 0); await t.sleep(150);
  same('Escape drops it', await tiles(), ['Back garden gate and shed', 'Driveway', 'Side alley', 'Front porch']);
  t.check('dialog still open', await t.js(`document.getElementById('editor').open`));
  // Keyboard: Enter picks, arrows go, Enter swaps.
  await t.js(`document.querySelector('#tiles .tile:nth-child(3) .editor-pick').focus()`);
  await t.tap('Enter', 13, 0, '\r'); await t.tap('ArrowUp', 38); await t.tap('Enter', 13, 0, '\r'); await t.sleep(100);
  same('keyboard swaps', await tiles(), ['Side alley', 'Driveway', 'Back garden gate and shed', 'Front porch']);
  t.check('focus stays on the tile', await t.js(`document.activeElement.getAttribute('aria-label')`) === 'Tile 1, Side alley');
  await t.tap('Enter', 13, 0, '\r'); await t.key('Escape', 'Escape', 27); await t.sleep(150);
  t.check('Escape only lets go', await t.js(`document.getElementById('editor').open && !document.querySelector('.held')`));
  t.check('every button has a name', await t.js(`[...document.querySelectorAll('#editor button')].every(b=>(b.getAttribute('aria-label')||b.textContent).trim())`));

  await t.click('#editor-name'); await t.type('Front of house'); await t.sleep(300); await t.shot('n-editor');
  await t.click('#editor-save'); await t.sleep(900);
  same('view order', await names(), ['Side alley', 'Driveway', 'Back garden gate and shed', 'Front porch']);
  await t.hover('.card:nth-child(2)'); await t.sleep(500); await t.shot('n-view');
  await t.click('.card:nth-child(2) .quick button:nth-child(1)'); await t.sleep(300);
  await t.click('.card:nth-child(3) .quick button:nth-child(1)'); await t.sleep(1300);
  t.check('two recordings at once', await t.js(`document.querySelectorAll('.card.recording').length`) === 2);
  t.check('quick action does not open the camera', await t.js(`document.getElementById('detail-view').hidden`));
  await t.click('.card:nth-child(1) .quick button:nth-child(2)'); await t.sleep(900); await t.shot('n-rec');
  await t.go(); await t.sleep(600);
  t.check('view kept after reload', await t.js(`document.getElementById('view-name').textContent`) === 'Front of house');
  await t.click('.card:nth-child(2) .cover'); await t.sleep(1500); await t.shot('n-detail');
  await t.click('#replay button:nth-of-type(2)'); await t.sleep(900);
  t.check('replay asks for 30 s', JSON.stringify(await t.js(`__mock.calls.filter(c=>c[0]==='save_replay')`)).includes('"seconds":30'));
  t.check('high-res picture in detail', await t.js(`document.querySelector('.screen video').videoWidth`) === 1280);
  await t.click('#nav-all'); await t.sleep(700);
  t.check('all cameras', await t.js(`document.querySelectorAll('.card').length`) === 6);
  await t.click('#side-views .nav'); await t.sleep(600); await t.click('#view-edit'); await t.sleep(500);
  same('opens as saved', await tiles(), ['Side alley', 'Driveway', 'Back garden gate and shed', 'Front porch']);
  await t.click('#editor-delete'); await t.sleep(700);
  t.check('deleted', await t.js(`document.querySelectorAll('#side-views .nav').length`) === 0);
  await t.click('.toast:last-child .btn'); await t.sleep(700);
  t.check('undo restores', await t.js(`document.querySelectorAll('#side-views .nav').length`) === 1);
  await t.size(820, 560); await t.sleep(700); await t.shot('n-small'); await t.click('.card .cover'); await t.sleep(900); await t.shot('n-small-detail');
};
