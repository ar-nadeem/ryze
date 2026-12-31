// A look at every screen that is built in, in both themes and at the smallest size.
export default async (t) => {
  await t.size(1440, 900); await t.go(); await t.js('localStorage.clear()'); await t.go(); await t.sleep(700);
  const ids = await t.js(`[...document.querySelectorAll('.side-nav [data-screen]')].map(e=>e.dataset.screen)`); console.log('screens', ids.join());
  for (const id of ids) { await t.click(`[data-screen="${id}"]`); await t.sleep(1500); await t.js(`__mock.setSettings({ appearance: { theme: 'light' } })`); await t.sleep(400); await t.shot(`s-${id}-light`); await t.js(`__mock.setSettings({ appearance: { theme: 'dark' } })`); await t.sleep(300); await t.shot(`s-${id}`); }
  await t.size(820, 560); await t.sleep(700); const h = await t.js(`document.getElementById('side-list').clientHeight`); t.check('camera list at 820x560', h >= 150, h); await t.shot('s-small');
  await t.size(1200, 640); await t.sleep(700); const h2 = await t.js(`document.getElementById('side-list').clientHeight`); t.check('camera list at 1200x640', h2 >= 200, h2); await t.shot('s-short');
  await t.size(1440, 900); await t.click('#nav-all'); await t.sleep(600); await t.click('.card .cover'); await t.sleep(1500); await t.shot('s-camera');
};
