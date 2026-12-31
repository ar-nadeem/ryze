// Signing in with an email address, a password and an API key.
export default async (t) => {
  await t.size(1280, 800); await t.go('?login'); await t.sleep(1500); await t.shot('key-empty');
  const off = () => t.js(`document.getElementById('signin').disabled`);
  t.check('nothing can be sent yet', await off());
  t.check('all of it fits the window', await t.js(`(({ scrollHeight: a, clientHeight: b, scrollWidth: c, clientWidth: d }) => a <= b && c <= d)(document.querySelector('.signin'))`));
  await t.click('#key-page'); await t.sleep(200);
  t.check('leads to the page with the key', await t.js(`__mock.calls.some(([c]) => c === 'open_key_page')`));
  for (const [id, text] of [['key-email', 'sam@example.com'], ['key-password', ' pass word '], ['key-id', 'id-1'], ['key-secret', 'key-1']]) { t.check('not without ' + id, await off()); await t.click('#' + id); await t.type(text); }
  await t.sleep(200); await t.shot('key-filled');
  await t.click('#signin'); await t.sleep(200);
  t.check('shows that it is busy', /Signing in/.test(await t.text('#signin')) && await off());
  t.check('sends all four', await t.js(`JSON.stringify(__login)`) === JSON.stringify({ email: 'sam@example.com', password: ' pass word ', id: 'id-1', key: 'key-1' }));
  await t.sleep(700); await t.shot('key-refused');
  t.check('shows what went wrong', /Invalid/.test(await t.text('#login-error')));
  t.check('keeps what was typed', await t.js(`document.getElementById('key-id').value`) === 'id-1' && !await off());
  await t.js(`Object.assign(__mock.s, { signed_in: true }); __mock.push()`); await t.sleep(500);
  t.check('forgets it after signing in', await t.js(`['key-email', 'key-password', 'key-id', 'key-secret'].every((id) => !document.getElementById(id)?.value)`));
  await t.size(820, 560); await t.go('?login&ready'); await t.sleep(700); await t.shot('key-small');
  t.check('can be scrolled to the end', await t.js(`(() => { const e = document.getElementById('use-offline'); e.scrollIntoView(); const r = e.getBoundingClientRect(); return r.height > 0 && r.bottom <= innerHeight; })()`));

  // Accounts with a two-step code.
  await t.size(1280, 800);
  const shown = (id) => t.js(`document.getElementById('${id}').offsetWidth > 0`);
  const start = async (from) => { await t.go('?login&code=' + from); await t.sleep(300); for (const id of ['key-email', 'key-password', 'key-id', 'key-secret']) { await t.click('#' + id); await t.type('x@y.z'); } await t.click('#signin'); await t.sleep(900); };
  for (const [from, words] of [['app', /authenticator app/], ['email', /email address/], ['sms', /your phone/]]) {
    await start(from); await t.shot('code-' + from);
    t.check(from + ' says where the code is', words.test(await t.text('#login-lede')));
    t.check(from + ' asks only for the code', await shown('code') && !await shown('key-email') && !await shown('key-page'));
    t.check(from + ' new code', await shown('code-again') === (from !== 'app'));
  }
  t.check('ready to type', await t.js(`document.activeElement.id`) === 'code');
  await t.click('#code-again'); await t.sleep(200); t.check('sends another', await t.js(`__mock.calls.some(([c]) => c === 'resend_code')`));
  await t.click('#code'); await t.type('111111'); await t.click('#code-send'); await t.sleep(900); await t.shot('code-wrong');
  t.check('a wrong code can be corrected', /Wrong code/.test(await t.text('#login-error')) && await shown('code'));
  await t.click('#code-cancel'); await t.sleep(300);
  t.check('back to the start, still filled in', await shown('key-email') && await t.js(`document.getElementById('key-email').value`) === 'x@y.z');
  await t.click('#signin'); await t.sleep(900); t.check('starts empty again', await t.js(`document.getElementById('code').value`) === '');
  await t.click('#code'); await t.type('123456'); await t.click('#code-send');
  t.check('the right code signs in', await t.until(`document.getElementById('login').hidden`) && await t.js(`__code`) === '123456');
};
