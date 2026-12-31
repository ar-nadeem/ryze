// Full screen for views, and how many of their cameras cycle.
export default async (t) => {
  const names = () => t.js(`[...document.querySelectorAll('.card .plate b')].map(b=>b.textContent)`);
  const text = (sel) => t.js(`document.querySelector(${JSON.stringify(sel)})?.textContent`);
  const shown = (sel) => t.js(`!!document.querySelector(${JSON.stringify(sel)})?.checkVisibility({opacityProperty:true,visibilityProperty:true})`);
  await t.size(1440, 900); await t.go(); await t.js('localStorage.clear()'); await t.go(); await t.sleep(800);
  await t.click('#view-new'); await t.sleep(600);
  const tiles = () => t.js(`[...document.querySelectorAll('#tiles .tile > span')].map(b=>b.textContent)`);
  const pins = () => t.js(`[...document.querySelectorAll('#tiles .tile')].map(e=>e.querySelector('.editor-pin')?.getAttribute('aria-pressed') ?? '-').join()`);
  for (let i = 0; i < 6; i++) { await t.click('#editor-others .editor-camera'); await t.sleep(60); }
  t.check('two on the next pages', await text('#editor-line h3') === 'On the next pages' && await t.js(`document.querySelectorAll('#editor-line .editor-camera').length`) === 2);
  t.check('nothing to keep without cycling', await pins() === '-,-,-,-');
  await t.click('#editor-cycle .switch'); await t.sleep(400);
  t.check('all take turns at first', await pins() === 'false,false,false,false' && await text('#editor-line h3') === 'Next in line');
  await t.click('#tiles .tile:nth-child(4) .editor-pin'); await t.sleep(100);
  t.check('any tile can stay', await pins() === 'false,false,false,true');
  const last = (await tiles())[3];
  await t.drag(await t.at('#tiles .tile:nth-child(4)'), await t.at('#tiles .tile:nth-child(2)')); await t.sleep(200);
  t.check('what stays, stays when moved', await pins() === 'false,true,false,false' && (await tiles())[1] === last, await pins());
  await t.click('#tiles .tile:nth-child(3) .editor-pin'); await t.sleep(100);
  t.check('explained', (await text('#editor-cycle-note')) === '2 tiles always shown, 2 tiles changing every 10 seconds', await text('#editor-cycle-note'));
  await t.click('#tiles .tile:nth-child(1) .editor-pin'); await t.sleep(100);
  t.check('one tile has to change', await t.js(`document.querySelector('#tiles .tile:nth-child(4) .editor-pin').disabled`));
  await t.click('#tiles .tile:nth-child(1) .editor-pin');
  for (let i = 0; i < 7; i++) await t.click('#editor-cycle .stepper button:first-child');
  await t.sleep(400); await t.shot('w-editor');
  for (const n of [3, 2, 1, 'all']) { await t.click(`#editor-modes [data-mode="${n}"]`); await t.sleep(300); await t.shot('w-editor-' + n); t.check('tiles for ' + n, (await tiles()).length === (n === 'all' ? 6 : n)); }
  await t.click('#editor-modes [data-mode="4"]'); await t.sleep(200);
  t.check('still kept', await pins() === 'false,true,true,false', await pins());
  await t.size(820, 560); await t.sleep(500); await t.shot('w-editor-small');
  t.check('buttons in reach when small', await t.js(`document.getElementById('editor-save').getBoundingClientRect().bottom <= innerHeight - 20`));
  await t.size(1440, 900); await t.sleep(400);
  await t.click('#editor-save'); await t.sleep(900);
  const first = await names(); await t.shot('w-view');
  t.check('four on screen', first.length === 4, first);
  t.check('toolbar says 2 of 4', await text('#moving-secs') === '2 of 4', await text('#moving-secs'));
  await t.click('#next'); await t.sleep(900);
  const second = await names();
  t.check('two stay, two change', second[1] === first[1] && second[2] === first[2] && !first.includes(second[0]) && !first.includes(second[3]), [first, second]);
  await t.sleep(3300); const third = await names();
  t.check('cycles by itself', JSON.stringify(third) !== JSON.stringify(second), third);
  await t.click('#view-full'); await t.sleep(900);
  t.check('fills the screen', await t.js(`document.documentElement.hasAttribute('data-wall') && !!document.fullscreenElement`));
  t.check('only cameras', !await shown('.side') && !await shown('.head') && !await shown('.tools'));
  const box = await t.js(`(()=>{const r=[...document.querySelectorAll('.card')].map(c=>c.getBoundingClientRect());return {n:r.length,w:Math.max(...r.map(x=>x.right))-Math.min(...r.map(x=>x.left)),h:Math.max(...r.map(x=>x.bottom))-Math.min(...r.map(x=>x.top)),W:innerWidth,H:innerHeight}})()`);
  t.check('cards reach the edges', box.n === 4 && (box.w >= box.W - 12 || box.h >= box.H - 12) && box.h <= box.H + 1, box);
  t.check('time is shown', await shown('#wall-time'));
  const a = await names(); await t.sleep(3400); const b = await names();
  t.check('cycles in full screen', a[1] === b[1] && a[2] === b[2] && a[0] !== b[0], [a, b]); await t.shot('w-wall');
  await t.hover('.card:nth-child(1)'); await t.sleep(500);
  t.check('bar comes with the pointer', await shown('#wall-exit')); await t.shot('w-wall-bar');
  await t.sleep(3000); t.check('bar leaves again', !await shown('#wall-exit'));
  await t.click('.card:nth-child(1) .cover'); await t.sleep(1200);
  t.check('a camera opens', !await t.js(`document.getElementById('detail-view').hidden`)); await t.shot('w-detail');
  await t.js(`document.getElementById('back')?.click()`); await t.sleep(1000);
  t.check('back on the wall', await t.js(`document.documentElement.hasAttribute('data-wall')`));
  await t.key('f', 'KeyF', 70); await t.sleep(700);
  t.check('F leaves', !await t.js(`document.documentElement.hasAttribute('data-wall') || !!document.fullscreenElement`) && await shown('.side'));
  for (const [n, times] of [[1, 1], [3, 2], [4, 1]]) {
    for (let i = 0; i < times; i++) { await t.click(n === 1 ? '#moving-less' : '#moving-more'); await t.sleep(700); }
    t.check(`${n} of 4`, await text('#moving-secs') === `${n} of 4`, await text('#moving-secs'));
    const p = await names(); await t.click('#next'); await t.sleep(800); const q = await names();
    t.check(`${4 - n} stay`, q.length === 4 && p.filter((x, i) => q[i] === x).length === 4 - n, [p, q]);
  }
  await t.go(); await t.sleep(700); t.check('kept after reload', await text('#moving-secs') === '4 of 4');
  // A view from before tiles could be chosen: the first cameras stay.
  await t.js(`(()=>{const s=JSON.parse(localStorage.views);const v=s.views.find(v=>v.id!=='all');delete v.pinned;v.moving=2;localStorage.views=JSON.stringify(s)})()`);
  await t.go(); await t.sleep(700); const old = await names(); await t.click('#next'); await t.sleep(800); const next = await names();
  t.check('older views still work', await text('#moving-secs') === '2 of 4' && old[0] === next[0] && old[1] === next[1] && old[2] !== next[2], [old, next]);
  await t.click('#moving-less'); await t.sleep(600);
  t.check('and are saved anew', await t.js(`(()=>{const v=JSON.parse(localStorage.views).views.find(v=>v.id!=='all');return v.moving === undefined && v.pinned.join()})()`) === '0,1,2');
  for (const w of [1200, 1000, 820]) { await t.size(w, 640); await t.sleep(600);
  t.check('toolbar fits ' + w, await t.js(`(()=>{const e=document.querySelector('.tools');return e.scrollWidth-e.clientWidth})()`) <= 1, await t.js(`(()=>{const e=document.querySelector('.tools');return [e.scrollWidth,e.clientWidth]})()`)); await t.shot('w-small-' + w); }
};
