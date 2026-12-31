// A player that comes back must not do what was asked of the one before.
export default async (t) => {
  await t.size(1280, 800); await t.go(); await t.click('[data-screen=sdcard]'); await t.sleep(2200);
  const state = () => t.js(`[...document.querySelectorAll('.player')].find(p=>p.offsetWidth)?.dataset.state`);
  const play = () => t.click('#sdcard-play');
  await play(); await t.sleep(1800); t.check('plays', await state() === 'playing', await state());
  await t.key(' ', 'Space', 32); await t.sleep(400); t.check('paused', await state() === 'paused', await state());
  await t.click('#nav-all'); await t.sleep(900); await t.click('[data-screen=sdcard]'); await t.sleep(1800); await play(); await t.sleep(2000); t.check('plays again after coming back', await state() === 'playing', await state());
};
