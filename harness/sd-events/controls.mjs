export default async (t) => {
  const sets = () => t.js(`__mock.calls.filter((c) => c[0] === 'set_camera_control').map((c) => c[1])`);
  const open = async (q = '', card = 1) => { await t.go(q); await t.sleep(300); await t.click(`.card:nth-child(${card}) .cover`); await t.sleep(700); await t.js(`document.querySelector('[data-panel=controls]').click()`); };
  const rows = () => t.until(`document.querySelector('.controls-row')`);
  const at = (id) => `[data-control=${id}]`;
  const show = async (id) => { await t.js(`document.querySelector('${at(id)}').scrollIntoView({ block: 'center' })`); await t.sleep(100); };
  const idle = (id) => t.until(`document.querySelector('${at(id)}').getAttribute('aria-busy') === 'false'`);
  await t.size(1280, 800); await open(); t.check('waits', await t.until(`document.querySelector('.controls-bone')`)); t.check('loads', await rows());
  t.check('groups in order', (await t.js(`[...document.querySelectorAll('.controls-sheet h3')].map((h) => h.textContent).join()`)) === 'Picture,Light,Detection,Sound,Device,About this camera');
  t.check('facts', (await t.text('.controls-facts')).includes('Cam v3') && (await t.text('.controls-facts')).includes('192.168.1.20'));
  await show('status_light'); await t.click(`${at('status_light')} .switch`); await t.sleep(80); t.check('switches at once and says it is busy', await t.js(`document.querySelector('${at('status_light')} .switch').ariaChecked === 'false' && document.querySelector('${at('status_light')}').ariaBusy === 'true'`)); await idle('status_light');
  t.check('sends', JSON.stringify((await sets())[0]) === '{"mac":"2CAA8E000000","id":"status_light","value":false}');
  await t.js(`__mock.x.set = 'The camera refused that'`); await t.click(`${at('status_light')} .switch`); t.check('refused: the old value returns, with the reason', await t.until(`document.querySelector('${at('status_light')} .switch').ariaChecked === 'false' && document.querySelector('${at('status_light')}').innerText.includes('The camera refused that')`)); await t.shot('t-ct-refused');
  const pick = (id, i) => t.js(`(()=>{const s=document.querySelector('${at(id)} select');s.value='${i}';s.dispatchEvent(new Event('change',{bubbles:true}))})()`);
  await pick('night_vision', 2); await idle('night_vision'); await t.sleep(400); t.check('a refused choice goes back', await t.js(`document.querySelector('${at('night_vision')} select').value`) === '0');
  await t.js(`__mock.x.set = null`); await pick('night_vision', 2); await idle('night_vision'); t.check('a choice', (await sets()).at(-1).value === 'off');
  t.check('unknown choice', (await t.text(at('night_trigger'))).includes('Not known') && (await t.text(at('night_trigger'))).includes('doesn’t say'));
  await pick('night_trigger', 1); await t.sleep(500); t.check('known once it answers', !(await t.text(at('night_trigger'))).includes('doesn’t say'));
  // Range: only when let go.
  await show('fps'); const n = (await sets()).length, r = await t.js(`(()=>{const r=document.querySelector('${at('fps')} input').getBoundingClientRect();return [r.x+r.width*.6,r.y+r.height/2,r.width]})()`);
  await t.mouse('mouseMoved', r[0], r[1]); await t.mouse('mousePressed', r[0], r[1]); for (let i = 1; i < 6; i++) await t.mouse('mouseMoved', r[0] + i * 10, r[1], { buttons: 1 }); await t.sleep(100);
  t.check('dragging shows the number and sends nothing', (await sets()).length === n && Number(await t.text(`${at('fps')} output`)) > 21, await t.text(`${at('fps')} output`)); await t.mouse('mouseReleased', r[0] + 50, r[1]); await t.sleep(400); t.check('letting go sends once', (await sets()).length === n + 1);
  await idle('fps'); const was = (await sets()).at(-1).value; await t.js(`document.querySelector('${at('fps')} input').focus()`); for (let i = 0; i < 5; i++) await t.keys('ArrowRight', 'ArrowRight', 39); await t.sleep(1000); t.check('arrow keys send once, at the end', (await sets()).length === n + 2 && (await sets()).at(-1).value === Math.min(30, was + 5) && was < 30, JSON.stringify((await sets()).at(-1)));
  // The spotlight.
  await show('spotlight'); t.check('the spotlight claims nothing', await t.js(`document.querySelectorAll('${at('spotlight')} [aria-pressed=true], ${at('spotlight')} [role=switch]').length`) === 0 && (await t.text(at('spotlight'))).includes('doesn’t say whether this is on')); await t.click(`${at('spotlight')} button:last-child`); await t.sleep(500); t.check('and says what it was told', (await t.text(at('spotlight'))).includes('You turned it on here')); await t.shot('t-ct-spot');
  // Actions ask first.
  await show('siren'); const k = (await sets()).length; await t.click(`${at('siren')} .btn`); await t.sleep(400); t.check('asks first', (await t.text('dialog[open]')).includes('loud siren') && (await sets()).length === k); await t.keys('Escape', 'Escape', 27); await t.sleep(400); t.check('Esc is a no', (await sets()).length === k && await t.js(`!document.querySelector('dialog[open]')`));
  await t.click(`${at('siren')} .btn`); await t.sleep(300); await t.click('dialog[open] [data-do=yes]'); await t.sleep(500); t.check('yes sends once', (await sets()).length === k + 1 && (await t.text(at('siren'))).includes('Sent to the camera')); await t.click(`${at('siren_off')} .btn`); await t.sleep(400); t.check('stopping doesn’t ask', (await sets()).at(-1).id === 'siren_off');
  await t.js(`__mock.x.sheet = 'The camera didn’t answer'`); await t.js(`document.querySelector('#controls-refresh').click()`); t.check('failure with a way out', await t.until(`document.querySelector('.controls-sheet .empty')?.innerText.includes('didn’t answer')`)); await t.shot('t-ct-failed'); await t.js(`__mock.x.sheet = null; document.querySelector('#controls-again').click()`); t.check('try again works', await rows());
  await open('', 6); t.check('a camera without settings', await t.until(`document.querySelector('.controls-sheet')?.innerText.includes('can’t change any settings')`)); await open('?slow=9000'); t.check('slow is explained', await t.until(`document.querySelector('.controls-none')?.innerText.includes('Still waiting')`, 8000));
};
