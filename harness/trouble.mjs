// The library when things go wrong, take long, or are many.
export default async (t) => {
  const open = async (q = '') => { await t.go(q); await t.until(`!!document.querySelector('[data-screen=library]')?.offsetWidth`); await t.sleep(400); await t.click('[data-screen=library]'); await t.until(`!!document.querySelector('.library')`); await t.sleep(500); };
  const id = (word) => t.js(`__mock.items().find((i) => i.id.includes('${word}')).id`);
  const view = async (word) => { const what = await id(word); for (let y = 0; y < 3000 && !(await t.js(`!!document.getElementById('library-${what}')`)); y += 300) { await t.js(`document.querySelector('.library-scroll').scrollTop = ${y}`); await t.sleep(80); } await t.js(`document.getElementById('library-${what}').click()`); await t.sleep(600); };
  await t.size(820, 560);
  await open('?liblag=1500'); t.check('skeletons while waiting', await t.js(`!!document.querySelector('.library-wait')`) && /Looking through/.test(await t.text('.library .titles p'))); await t.shot('l-wait');
  t.check('then the files', await t.until(`document.querySelectorAll('.library-card').length > 5`));
  await open('?empty'); t.check('empty', /Nothing saved yet/.test(await t.text('.library .empty'))); await t.shot('l-empty');
  await t.click('.library .empty .btn'); await t.sleep(900); t.check('leads to the cameras', await t.js(`!!document.getElementById('grid-view')?.offsetWidth`));
  await open('?libfail'); t.check('error', /recordings folder can’t be read/.test(await t.text('.library .empty'))); await t.shot('l-error');
  await t.js(`__mock.repair()`); await t.click('.library .empty .btn'); t.check('try again', await t.until(`document.querySelectorAll('.library-card').length > 5`));

  await open(); await t.sleep(500);
  t.check('missing thumbnail shows an icon', await t.js(`document.querySelector('.library-scroll').scrollTop = 700`).then(() => 1) && await t.until(`!!document.querySelector('[data-p=missing]')`)); await t.shot('l-nothumb');
  await view('broken'); t.check('broken video', await t.until(`/This video can’t be played/.test(document.querySelector('.library-trouble')?.textContent)`)); await t.shot('l-broken');
  await t.js(`__mock.setItems((all) => all.filter((i) => !i.id.includes('broken')))`); await t.sleep(700);
  t.check('gone file', /no longer there/.test(await t.text('.library-trouble')) && await t.js(`document.getElementById('library-delete').disabled`)); await t.shot('l-gone');
  await t.tap('Escape', 27); await t.sleep(500);
  await view('slow'); await t.sleep(3200); t.check('slow video says so', /Getting this video ready/.test(await t.text('.library-slow') ?? '')); await t.shot('l-slow');
  t.check('and then plays', await t.until(`document.querySelector('.library-player video').currentTime > .2`, 6000) && await t.js(`!document.querySelector('.library-slow')`));
  // More becomes known about the file while it plays.
  await t.js(`__mock.setItems((all) => all.map((i) => i.id.includes('slow') ? { ...i, bytes: 123e6 } : i))`); await t.sleep(700);
  t.check('plays on when the list changes', await t.js(`document.querySelector('.library-player video').currentTime > .8`) && /123 MB/.test(await t.text('.library-viewer .titles p')));
  await t.tap('Escape', 27); await t.sleep(400);

  await open('?expfail&delfail'); await t.js(`document.querySelector('.library-card[data-type=recording]').click()`); await t.until(`document.querySelector('.library-player video')?.currentTime > .2`);
  await t.tap('t', 84); await t.sleep(400); await t.click('#library-export'); await t.sleep(1000);
  t.check('failed export stays open', await t.js(`!!document.querySelector('.library-trim') && /not enough space/.test(document.getElementById('toasts').textContent)`)); await t.shot('l-expfail');
  await t.tap('Escape', 27); await t.sleep(200); await t.tap('Delete', 46); await t.sleep(400); await t.click('.library dialog[open] .danger'); await t.sleep(700);
  t.check('failed delete keeps the file', await t.js(`!!document.querySelector('.library-viewer') && !document.querySelector('.library-trouble') && /Stop the recording/.test(document.getElementById('toasts').textContent)`));

  // Two thousand
  await t.size(1280, 800); await open('?lib=2000'); await t.sleep(500);
  t.check('2,000 files', /^2000 files/.test(await t.text('.library .titles p')));
  const result = JSON.parse(await t.js(`(async () => {
    const s = document.querySelector('.library-scroll'); const gaps = []; let last = performance.now(), most = 0;
    for (let i = 0; i < 150; i++) { s.scrollTop += 420; await new Promise(requestAnimationFrame); const n = performance.now(); gaps.push(n - last); last = n; most = Math.max(most, document.querySelectorAll('.library-card').length); }
    gaps.sort((a, b) => a - b); const field = document.getElementById('library-search'); const t0 = performance.now(); field.value = 'porch'; field.dispatchEvent(new Event('input', { bubbles: true })); await new Promise(requestAnimationFrame); const find = performance.now() - t0;
    return JSON.stringify({ median: gaps[75], p95: gaps[142], worst: gaps[149], most, find, blank: !document.querySelector('.library-card') });
  })()`));
  t.check('scrolls smoothly', result.p95 < 34 && result.most < 80 && !result.blank, JSON.stringify(result));
  t.check('searches at once', result.find < 60, result.find);
};
