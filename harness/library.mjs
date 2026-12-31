// The library: main paths, keyboard, trimming, errors.
export default async (t) => {
  const last = (name) => t.js(`JSON.stringify(__mock.calls.findLast((c) => c[0] === '${name}')?.[1] ?? null)`).then(JSON.parse);
  const video = (what) => t.js(`document.querySelector('.library-player video').${what}`);
  const open = async (q = '') => { await t.go(q); await t.until(`!!document.querySelector('[data-screen=library]')?.offsetWidth`); await t.sleep(500); await t.click('[data-screen=library]'); await t.until(`!!document.querySelector('.library')`); await t.sleep(500); };
  const cards = () => t.js(`document.querySelectorAll('.library-card').length`);
  const picked = () => t.js(`document.querySelector('.library-bar b')?.textContent ?? ''`);
  await t.size(1280, 800); await open('?rooms');
  t.check('counts and size', /^240 files, /.test(await t.text('.library .titles p')), await t.text('.library .titles p'));
  t.check('days', (await t.text('.library-head h2')) === 'Today');
  t.check('only what is in view', (await cards()) < 60, await cards());
  t.check('no request per file', t.asked.thumbs < 80, t.asked.thumbs);

  // Filters
  await t.click('[data-type=sd]'); await t.sleep(200);
  t.check('type', await t.js(`[...document.querySelectorAll('.library-card')].every((c) => c.dataset.type === 'sd')`) && /of 240/.test(await t.text('.library .titles p')), await t.text('.library .titles p'));
  await t.click('[data-type=clip]'); await t.sleep(200);
  t.check('clips are told by name', await t.js(`[...document.querySelectorAll('.library-card')].every((c) => c.title.includes('_clip_'))`) && (await cards()) > 5);
  await t.click('.library-chip[data-type=all]');
  const choose = (label, value) => t.js(`(()=>{const s=document.querySelector('.library select[aria-label=${label}]');s.value=${JSON.stringify(value)};s.dispatchEvent(new Event('change',{bubbles:true}))})()`);
  await choose('Room', 'Outside'); await t.sleep(200);
  t.check('room', await t.js(`(()=>{const n=[...document.querySelectorAll('.library-card > b')].map((b)=>b.textContent);return n.length>0&&n.every((x)=>['Front porch','Driveway'].includes(x))})()`));
  await choose('Camera', '2CAA8E000011'); await t.sleep(200);
  t.check('room and camera', await t.js(`[...document.querySelectorAll('.library-card > b')].every((b)=>b.textContent==='Driveway')`));
  await choose('Date', 'yesterday'); await t.sleep(200);
  t.check('date', await t.js(`document.querySelectorAll('.library-head h2').length === 1 && document.querySelector('.library-head h2').textContent === 'Yesterday'`));
  await t.tap('/', 191); t.check('slash goes to search', await t.js(`document.activeElement.id`) === 'library-search');
  await t.type('zzz'); await t.sleep(200);
  t.check('nothing found says so', /No files match/.test(await t.text('.library .empty'))); await t.shot('l-none');
  await t.click('.library .empty .btn'); await t.sleep(200);
  t.check('clear filters', /^240 files/.test(await t.text('.library .titles p')));
  await choose('Date', 'range'); await t.sleep(200);
  t.check('own dates', await t.js(`document.querySelectorAll('.library-date').length`) === 2); await t.shot('l-dates');
  await choose('Date', 'any');
  await choose('Sort', 'largest'); await t.sleep(200);
  t.check('sort by size', await t.js(`(()=>{const n=[...document.querySelectorAll('.library-card p span:last-child')].slice(0,8).map((b)=>parseFloat(b.textContent));return n.every((x,i)=>!i||n[i-1]>=x)})()`) && await t.js(`!document.querySelector('.library-head')`));
  await choose('Sort', 'newest'); await t.sleep(300);

  // Selecting
  await t.js(`document.activeElement.blur()`);
  await t.tap('ArrowRight', 39); await t.tap('ArrowRight', 39); await t.tap(' ', 32); await t.sleep(100);
  t.check('space selects', (await picked()) === '1 selected');
  await t.tap('ArrowRight', 39, 8); await t.tap('ArrowDown', 40, 8); await t.sleep(100);
  t.check('shift and arrows select a range', (await picked()) === '6 selected', await picked()); await t.shot('l-keys');
  await t.tap('a', 65, 2); await t.sleep(200); t.check('ctrl a', (await picked()) === '240 selected');
  await t.tap('Escape', 27); await t.sleep(200); t.check('escape clears', (await picked()) === '');
  await t.hover('.library-card'); await t.sleep(300); await t.click('.library-tick'); await t.sleep(200);
  const at = await t.js(`(()=>{const r=document.querySelectorAll('.library-card')[3].getBoundingClientRect();return [r.x+80,r.y+60]})()`);
  await t.press(...at, 8); await t.sleep(200); t.check('shift and click', (await picked()) === '4 selected', await picked());
  await t.tap('Delete', 46); await t.sleep(500);
  t.check('asks first', /4 files go to the Recycle Bin/.test(await t.text('.library dialog[open] p')) && (await last('library_delete')) === null); await t.shot('l-delete');
  await t.tap('Escape', 27); await t.sleep(400); t.check('escape keeps them', (await last('library_delete')) === null && (await picked()) === '4 selected');
  await t.tap('Delete', 46); await t.sleep(400); await t.click('.library dialog[open] .danger'); await t.sleep(900);
  t.check('deleted', (await last('library_delete'))?.ids.length === 4 && /^236 files/.test(await t.text('.library .titles p')) && (await picked()) === '');

  // Scrolling
  await t.js(`document.querySelector('.library-scroll').scrollTop = 3000`); await t.sleep(500);
  t.check('says which day', await t.js(`!!document.querySelector('.library-day')`)); await t.shot('l-scrolled');

  // Viewer
  await t.js(`document.querySelectorAll('.library-card[data-type=recording]')[4].scrollIntoView({block:'center'})`); await t.sleep(400);
  const top = await t.js(`document.querySelector('.library-scroll').scrollTop`);
  await t.js(`document.querySelectorAll('.library-card[data-type=recording]')[4].click()`);
  t.check('plays', await t.until(`(document.querySelector('.library-player video')?.currentTime ?? 0) > .3`));
  t.check('named', (await t.text('.library-viewer h1')).length > 3 && /Recording · 2560 × 1440/.test(await t.text('.library-viewer .titles p')), await t.text('.library-viewer .titles p'));
  await t.tap(' ', 32); await t.sleep(200); t.check('space pauses', await video('paused'));
  await t.tap('5', 53); await t.sleep(400); t.check('5 goes to the middle', Math.abs(await video('currentTime') - 30) < .6, await video('currentTime'));
  await t.tap('ArrowRight', 39); await t.sleep(400); t.check('arrow skips 5 s', Math.abs(await video('currentTime') - 35) < .6, await video('currentTime'));
  await t.tap('j', 74); await t.sleep(400); t.check('j goes back 10 s', Math.abs(await video('currentTime') - 25) < .6, await video('currentTime'));
  await t.tap('m', 77); await t.sleep(100); t.check('m mutes', await video('muted'));
  await t.tap('?', 191); await t.sleep(400); t.check('shortcuts', await t.js(`!!document.querySelector('.library-viewer dialog[open]')`)); await t.shot('l-help'); await t.tap('Escape', 27); await t.sleep(300);
  t.check('the viewer stays', await t.js(`!!document.querySelector('.library-viewer')`));
  await t.hover('.library-media'); await t.sleep(300); await t.shot('l-paused');
  // Dragging the player's own timeline must not take the keys away.
  const [lx, ly, lw] = await t.js(`(()=>{const r=document.querySelector('.player-line input').getBoundingClientRect();return [r.x,r.y+r.height/2,r.width]})()`);
  await t.drag([lx + lw * .4, ly], [lx + lw * .8, ly]); await t.sleep(500);
  t.check('scrubbing', Math.abs(await video('currentTime') - 48) < 1.5, await video('currentTime'));
  await t.tap(' ', 32); await t.sleep(400); t.check('space still works after scrubbing', !(await video('paused'))); await t.tap(' ', 32);
  await t.tap('f', 70); await t.sleep(700); t.check('full screen', await t.js(`document.fullscreenElement?.className`) === 'library-stage');
  await t.tap('Escape', 27); await t.sleep(500); t.check('and back', await t.js(`!document.fullscreenElement && !!document.querySelector('.library-viewer')`));

  // Trimming
  await t.tap('2', 50); await t.sleep(400); await t.tap('t', 84); await t.sleep(500);
  t.check('trim opens at the picture', await t.js(`document.getElementById('library-from').getAttribute('aria-valuenow')`) === '12.0', await t.js(`document.getElementById('library-from').getAttribute('aria-valuenow')`));
  await t.js(`document.getElementById('library-to').focus()`); for (let i = 0; i < 3; i++) await t.tap('ArrowLeft', 37, 8); await t.tap('ArrowRight', 39);
  t.check('keys move the end', await t.js(`document.getElementById('library-to').getAttribute('aria-valuenow')`) === '24.1', await t.js(`document.getElementById('library-to').getAttribute('aria-valuenow')`));
  await t.sleep(300); t.check('and show the picture there', Math.abs(await video('currentTime') - 24.1) < .2, await video('currentTime'));
  const box = await t.js(`(()=>{const r=document.querySelector('.library-line').getBoundingClientRect();return [r.x,r.y+r.height/2,r.width]})()`);
  await t.drag([box[0] + box[2] * .2 - 6, box[1]], [box[0] + box[2] * .3, box[1]]); await t.sleep(400);
  t.check('drag the start', Math.abs(Number(await t.js(`document.getElementById('library-from').getAttribute('aria-valuenow')`)) - 18) < .5, await t.js(`document.getElementById('library-from').getAttribute('aria-valuenow')`));
  await t.js(`document.activeElement.blur()`); await t.js(`(()=>{const v=document.querySelector('.library-player video');v.currentTime=23.2})()`); await t.sleep(300);
  await t.tap(' ', 32); await t.sleep(1800);
  t.check('stops at the end of the part', await video('paused') && Math.abs(await video('currentTime') - 24.1) < .25, await video('currentTime'));
  await t.tap(' ', 32); await t.sleep(500); t.check('plays the part again', !(await video('paused')) && Math.abs(await video('currentTime') - 18.4) < .9, await video('currentTime')); await t.tap(' ', 32);
  await t.click('#library-export'); await t.sleep(150); t.check('busy while saving', await t.js(`document.getElementById('library-export').classList.contains('busy')`)); await t.shot('l-saving'); await t.sleep(900);
  const made = await last('export_clip'); t.check('exports the part', Math.abs(made?.from - 18) < .5 && Math.abs(made?.to - 24.1) < .11, JSON.stringify(made));
  t.check('trim closes, toast', await t.js(`!document.querySelector('.library-trim') && /Clip saved/.test(document.getElementById('toasts').textContent)`)); await t.shot('l-saved');
  await t.click('#toasts .btn'); await t.sleep(900); t.check('show clip', /Clip ·/.test(await t.text('.library-viewer .titles p')), await t.text('.library-viewer .titles p'));
  const place = await t.text('.library-place'); await t.tap('PageDown', 34); await t.sleep(400); t.check('next', (await t.text('.library-place')) !== place, `${place} > ${await t.text('.library-place')}`);
  await t.tap('PageUp', 33); await t.sleep(300); t.check('previous', (await t.text('.library-place')) === place);
  await t.tap('Delete', 46); await t.sleep(400); await t.click('.library dialog[open] .danger'); await t.sleep(900);
  t.check('delete goes on with the next', await t.js(`!!document.querySelector('.library-viewer')`) && (await t.text('.library-place')) === place.replace('237', '236'), await t.text('.library-place'));
  await t.click('.library-viewer [aria-label="Watch this camera live"]'); await t.sleep(1000); t.check('opens the camera', await t.js(`!!document.getElementById('detail-view')?.offsetWidth`));
  await t.tap('Escape', 27); await t.sleep(1200); t.check('back is the same file', (await t.text('.library-place')) === place.replace('237', '236'));
  await t.tap('Escape', 27); await t.sleep(500); t.check('escape closes', await t.js(`!document.querySelector('.library-viewer')`));
  t.check('the video is gone too', await t.js(`!document.querySelector('.library video')`));
  t.check('at the same place', await t.js(`document.querySelector('.library-at') !== null`), top);

  // Links from elsewhere, and leaving
  await t.click('[data-screen=dashboard]'); await t.sleep(900); await t.click('[data-screen=library]'); await t.sleep(700);
  t.check('remembers the scroll', (await t.js(`document.querySelector('.library-scroll').scrollTop`)) > 0);
  t.check('stops listening', await t.js(`__mock.handlers.library.length`) === 1, await t.js(`__mock.handlers.library.length`));
};
