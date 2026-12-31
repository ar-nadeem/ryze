// The start screen, the default colours, and the way to a new version.
export default async (t) => {
  await t.size(1280, 800); await t.go('?login'); await t.sleep(2500);
  const page = await t.js(`document.getElementById('login').innerText`);
  t.check('start screen has the new line', /straight from\s+your own cameras/i.test(page), page.replace(/\s+/g, ' '));
  t.check('no brand name on the start screen', !/wyze/i.test(page));
  t.check('wears the logo colours', await t.js(`document.documentElement.dataset.theme + document.documentElement.dataset.accent`) === 'ryzeryze');
  await t.shot('u-login'); await t.js(`Object.assign(__mock.s, { exchanging: true }); __mock.push()`); await t.sleep(400);
  t.check('nor while signing in', !/wyze/i.test(await t.js(`document.getElementById('login').innerText`)));
  await t.go(); t.check('nothing to update at first', await t.js(`document.getElementById('update').hidden`)); await t.shot('u-grid');
  t.check('no brand name in the grid', !/wyze/i.test(await t.js(`document.body.innerText`)));
  await t.js(`window.__newVersion = '0.9.0'; window.__TAURI__.core.invoke('check_update')`);
  t.check('says there is a new version', await t.until(`/Ryze 0.9.0 is available/.test(document.getElementById('toasts').innerText)`));
  t.check('keeps a place in the sidebar', await t.until(`/Update to 0.9.0/.test(document.getElementById('update').innerText)`));
  await t.sleep(500); await t.shot('u-available'); await t.click('#update');
  t.check('asks first, with what is new', await t.until(`/Update to Ryze 0.9.0\\?[^]*Faster start/.test(document.querySelector('dialog[open]')?.innerText)`));
  await t.sleep(400); await t.shot('u-question'); await t.click('#update-later'); await t.sleep(400);
  t.check('later does nothing', !await t.js(`__mock.calls.some(([c]) => c === 'install_update')`));
  await t.click('#update'); await t.sleep(400); await t.click('#update-now');
  t.check('shows the download', await t.until(`/55%/.test(document.getElementById('update').innerText)`));
  t.check('says when it failed', await t.until(`/connection was lost/.test(document.getElementById('toasts').innerText)`));
  t.check('offers another try', await t.until(`/again/.test(document.getElementById('update').innerText)`));
  await t.js(`document.querySelector('[data-screen=settings], #nav-settings')?.click()`); await t.sleep(900);
  await t.js(`[...document.querySelectorAll('.settings-nav button, .settings-nav a')].find((b) => /About/.test(b.textContent))?.click()`); await t.sleep(700);
  await t.shot('u-about'); await t.js(`window.__newVersion = undefined; document.getElementById('settings-check').click()`);
  t.check('looks when asked', await t.until(`/newest version/.test(document.getElementById('settings-update').innerText)`));
};
