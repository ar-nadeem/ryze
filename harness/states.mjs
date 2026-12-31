// What the screens say when there is nothing to show.
export default async (t) => {
  await t.size(1280, 800);
  const big = () => t.js(`[...document.querySelectorAll('.stage .btn .i')].filter(i=>i.checkVisibility()&&i.getBoundingClientRect().width>20).length`);
  const shot = async (name) => { t.check(`${name}: icons in buttons are small`, await big() === 0); await t.shot('e-' + name); };
  for (const id of ['grid', 'search', 'sdcard', 'library', 'notifications', 'dashboard']) { await t.go('?n=0&empty'); if (id !== 'grid') await t.click(`[data-screen="${id}"]`); await t.sleep(1500); await shot(`none-${id}`); }
  await t.go(); await t.js(`__TAURI__.core.invoke = ((old) => (c, a) => ['sd_recordings', 'search_events', 'load_events'].includes(c) ? Promise.reject('The camera did not answer') : old(c, a))(__TAURI__.core.invoke)`);
  for (const id of ['search', 'sdcard']) { await t.click(`[data-screen="${id}"]`); await t.sleep(1200); await shot(`fail-${id}`); }
  await t.go(); await t.click('#offline'); await t.sleep(400); await t.click('[data-screen=search]'); await t.sleep(700); await shot('offline-search'); await t.click('#side-list .side-cam'); await t.sleep(900); await shot('offline-camera');
};
