// Local network only: the switch, the sign-in screen, and no cloud calls.
export default async (t) => {
  const shown = (id) => t.js(`(()=>{const e=document.getElementById(${JSON.stringify(id)});return !!e&&e.offsetWidth>0})()`);
  const on = () => t.js(`document.getElementById('offline').getAttribute('aria-checked')`);
  const called = (name) => t.js(`__mock.calls.filter((c) => c[0] === '${name}').length`);
  await t.size(1440, 900); await t.go(); await t.js('localStorage.clear()'); await t.go(); await t.sleep(700);
  t.check('off at first', await on() === 'false');
  await t.click('#offline'); await t.sleep(600);
  t.check('switch turns it on', await on() === 'true');
  t.check('through the settings', await t.js(`__mock.calls.findLast((c) => c[0] === 'set_settings')[1].settings.network.offline`));
  await t.shot('o-grid');
  await t.click('.card:nth-child(1) .cover'); await t.sleep(1200);
  t.check('events say why they are missing', (await t.js(`document.getElementById('event-list').innerText`)).includes('Not available offline'));
  t.check('no cloud call while offline', await called('load_events') === 0);
  await t.shot('o-detail');
  await t.click('#offline'); await t.sleep(1500);
  t.check('events load when back online', await t.js(`document.querySelectorAll('.event').length`) === 9);
  await t.size(820, 560); await t.sleep(400); await t.hover('#offline'); await t.sleep(900); await t.shot('o-small');

  await t.size(1440, 900); await t.go('?login'); await t.sleep(700);
  t.check('no offline button without saved cameras', !await shown('use-offline'));
  await t.js(`document.getElementById('use-offline').click()`); await t.sleep(500);
  t.check('a refusal is explained', (await t.js(`document.getElementById('toasts').innerText`)).includes('Sign in once first'));
  await t.js(`Object.assign(__mock.s, { offline: true }); __mock.push()`); await t.sleep(400);
  t.check('stuck offline: only Turn off', await shown('offline-off') && !await shown('signin') && !await shown('use-offline'));
  await t.shot('o-stuck');
  await t.click('#offline-off'); await t.sleep(500);
  t.check('turned off: sign in again', await shown('signin') && !await shown('offline-off'));

  await t.go('?login&ready'); await t.sleep(700); await t.shot('o-login');
  await t.click('#use-offline'); await t.sleep(1200);
  t.check('cameras without signing in', await t.js(`document.querySelectorAll('.card').length`) === 6 && await on() === 'true');
};
