// The question after the first sign-in.
export default async (t) => {
  const shown = (id) => t.js(`(document.getElementById('${id}')?.offsetWidth ?? 0) > 0`);
  const saved = () => t.js(`(({ recording: r, startup: s }) => ({ replay: r?.replay, welcomed: s.welcomed }))(__mock.calls.filter(([c]) => c === 'set_settings').at(-1)?.[1].settings ?? { startup: {} })`);
  const fits = () => t.js(`(({ scrollHeight: a, clientHeight: b, scrollWidth: c, clientWidth: d }) => a <= b && c <= d)(document.querySelector('.welcome .signin'))`);
  await t.size(1280, 800); await t.go('?login&welcome'); await t.sleep(600);
  t.check('not before signing in', await shown('login') && !await shown('welcome'));
  await t.js(`Object.assign(__mock.s, { signed_in: true }); __mock.push()`);
  t.check('comes after signing in', await t.until(`document.getElementById('welcome')?.offsetWidth > 0`) && !await shown('login') && !await shown('shell'));
  t.check('the question has the keyboard', await t.until(`document.activeElement.tagName === 'H1'`));
  await t.sleep(7000); await t.shot('w-question'); t.check('fits', await fits());
  await t.click('#welcome-no');
  t.check('goes on to the cameras', await t.until(`document.getElementById('shell').offsetWidth > 0 && !document.getElementById('welcome')`));
  t.check('no is saved', JSON.stringify(await saved()) === '{"replay":false,"welcomed":true}', JSON.stringify(await saved()));
  await t.until(`document.querySelector('.card canvas')?.width > 300`, 8000); await t.sleep(600);
  const replays = `[...document.querySelectorAll('[aria-label="Save the last 30 seconds"], #replay')].filter((e) => getComputedStyle(e).display !== 'none').length`;
  t.check('no save buttons on the cards', await t.js(replays) === 0);
  await t.click('.card:nth-child(1) .cover'); await t.sleep(1200); t.check('nor beside a camera', await t.js(replays) === 0); await t.shot('w-off');
  await t.click('[data-screen=settings]'); await t.sleep(900);
  await t.js(`[...document.querySelectorAll('[data-item=Replay] .switch')][0]?.scrollIntoView({ block: 'center' })`); await t.sleep(300);
  if (!await t.js(`!!document.querySelector('[data-item=Replay] .switch')`)) { await t.js(`[...document.querySelectorAll('button')].find((b) => b.textContent.trim() === 'Recording').click()`); await t.sleep(700); }
  t.check('Settings shows it off', await t.js(`document.querySelector('[data-item=Replay] .switch').getAttribute('aria-checked')`) === 'false'); await t.shot('w-settings');
  await t.click('[data-item=Replay] .switch'); await t.sleep(400); t.check('and turns it on', (await saved()).replay === true);
  t.check('the buttons are back', await t.js(replays) > 0);

  await t.size(820, 560); await t.go('?welcome'); await t.sleep(800); await t.shot('w-small');
  t.check('small: both answers can be reached', await t.js(`['welcome-yes', 'welcome-no'].every((id) => { const e = document.getElementById(id); e.scrollIntoView({ block: 'nearest' }); const r = e.getBoundingClientRect(); return r.height > 0 && r.top >= 0 && r.bottom <= innerHeight; })`));
  await t.click('#welcome-yes'); await t.until(`!document.getElementById('welcome')`);
  t.check('yes is saved', JSON.stringify(await saved()) === '{"replay":true,"welcomed":true}');
  await t.size(1280, 800); await t.go('?welcome&light'); await t.sleep(7000); await t.shot('w-light');
  await t.go(); await t.sleep(500); t.check('never again after that', !await shown('welcome') && await shown('shell'));
};
