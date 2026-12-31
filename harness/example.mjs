// Needs a build with example/rooms copied into src/screens.
export default async (t) => {
  await t.size(1440, 900); await t.go(); await t.js('localStorage.clear()'); await t.go(); await t.sleep(600);
  t.check('badge counts', await t.js(`document.querySelector('[data-screen=rooms] .ui-badge').textContent`) === '6');
  await t.click('[data-screen=rooms]'); await t.sleep(900);
  await t.js(`document.querySelector('.ui-line .field').focus()`); await t.type('Porch'); await t.key('Enter', 'Enter', 13); await t.sleep(400);
  t.check('saved', await t.js(`__mock.calls.findLast((c) => c[0] === 'set_settings')[1].settings.rooms['2CAA8E000000']`) === 'Porch');
  t.check('badge follows', await t.js(`document.querySelector('[data-screen=rooms] .ui-badge').textContent`) === '5');
  t.check('listening', await t.js(`__mock.handlers.notification.length`) === 1);
  await t.shot('x-rooms');
  await t.click('.ui-line .btn'); await t.sleep(900);
  t.check('opens a camera', await t.js(`document.getElementById('d-name').textContent`) === 'Front porch');
  t.check('stopped listening', await t.js(`__mock.handlers.notification.length`) === 0);
  await t.key('Escape', 'Escape', 27); await t.sleep(800);
  t.check('back to where it came from', await t.js(`!!document.querySelector('.ui-panel')`));
  await t.click('.view:not([hidden]) .head .btn'); await t.sleep(500); await t.shot('x-confirm'); await t.click('dialog[open] .danger'); await t.sleep(400);
  t.check('confirmed', await t.js(`document.querySelector('[data-screen=rooms] .ui-badge').textContent`) === '6');
  await t.size(820, 560); await t.sleep(500); await t.shot('x-small');
};
