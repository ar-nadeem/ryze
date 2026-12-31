export default async (t) => {
  const open = async (q = '') => { await t.go(q); await t.click('[data-screen=notifications]'); await t.sleep(700); };
  const badge = () => t.js(`document.querySelector('[data-screen=notifications] .ui-badge')?.textContent ?? '0'`);
  const rows = () => t.js(`document.querySelectorAll('.notifications-row').length`);
  const text = (sel) => t.js(`document.querySelector(${JSON.stringify(sel)})?.innerText ?? null`);
  const calls = (name) => t.js(`__mock.calls.filter((c) => c[0] === '${name}').length`);
  const pick = (id, value) => t.js(`(()=>{const e=document.getElementById('${id}');const s=e.querySelector('select')??e;s.value=${JSON.stringify(value)};s.dispatchEvent(new Event('change',{bubbles:true}))})()`);
  await t.size(1280, 800); await t.go(); await t.js('localStorage.clear(); sessionStorage.clear()'); await t.go(); await t.sleep(300);
  t.check('badge before opening', await badge() === '3', await badge());
  await t.js(`__mock.emit('notification', { id: 'x1', ts: Date.now(), kind: 'person', mac: '2CAA8E000011', camera: 'Driveway', title: 'Person at Driveway', body: '', read: false })`); await t.sleep(200);
  t.check('badge counts while closed', await badge() === '4');
  await t.click('[data-screen=notifications]'); await t.sleep(700);
  t.check('all of them, newest first', await rows() === 9 && (await text('.notifications-row b')) === 'Person at Driveway', await rows());
  const heads = await t.js(`[...document.querySelectorAll('.notifications-list h3')].map((h) => h.textContent)`); t.check('grouped by day', heads.length >= 3 && new Set(heads).size === heads.length, heads.join(' | ')); await t.shot('n-1280');
  await t.js(`__mock.emit('notification', { id: 'x2', ts: Date.now(), kind: 'motion', mac: '2CAA8E000000', camera: 'Front porch', title: 'Motion at Front porch', body: '', read: false })`); await t.sleep(300);
  t.check('a new one appears at the top', (await text('.notifications-row b')) === 'Motion at Front porch' && await badge() === '5');

  await pick('notifications-kind', '1'); await t.sleep(300); t.check('filter by kind', await rows() === 2, await rows());
  await pick('notifications-camera', '2CAA8E000011'); await t.sleep(300); t.check('and by camera', await rows() === 1);
  await pick('notifications-camera', '2CAA8E009999'); await t.sleep(300); t.check('no matches', /No matches/.test(await text('.notifications'))); await t.shot('n-nomatch');
  await t.click('.notifications .empty .btn'); await t.sleep(300); t.check('clear filters', await rows() === 10);
  await t.click('#notifications-unread'); await t.sleep(300); t.check('unread only', await rows() === 5); await t.click('#notifications-unread'); await t.sleep(300);

  await t.click('#notifications-mute'); await t.sleep(300); t.check('quiet for an hour', /Quiet until/.test(await text('.view:not([hidden]) .titles p')) && (await text('#notifications-mute')) === 'End quiet'); await t.shot('n-quiet');
  await t.js(`__mock.emit('muted', { until: null })`); await t.sleep(200); t.check('ended from the tray', (await text('#notifications-mute')) === 'Quiet for an hour');
  await t.click('#notifications-dnd'); await t.sleep(300); t.check('Do Not Disturb', await t.js(`__mock.settings().notifications.dnd.on`) === true && /Quiet (from|until)/.test(await text('.view:not([hidden]) .titles p')), await text('.view:not([hidden]) .titles p')); await t.click('#notifications-dnd'); await t.sleep(300);
  await t.js(`document.querySelector('.notifications-row').focus()`); await t.key('ArrowDown', 'ArrowDown', 40); await t.key('ArrowDown', 'ArrowDown', 40); t.check('arrow keys move', await t.js(`[...document.querySelectorAll('.notifications-row')].indexOf(document.activeElement)`) === 2);
  await t.key('End', 'End', 35); t.check('End goes to the last', await t.js(`[...document.querySelectorAll('.notifications-row')].indexOf(document.activeElement)`) === 9); await t.key('Home', 'Home', 36);
  await t.send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13, text: '\r' }); await t.sleep(900);
  t.check('Enter opens the camera', await t.js(`document.getElementById('d-name').textContent`) === 'Front porch'); t.check('and reads that one', await badge() === '4', await badge());
  await t.key('Escape', 'Escape', 27); await t.sleep(900); t.check('back to the history', await rows() === 10);
  await t.js(`[...document.querySelectorAll('.notifications-row')].at(-1).click()`); await t.sleep(400); t.check('a camera that is gone opens nothing', await rows() === 10);

  await t.js(`__mock.fail.add('mark_notifications_read')`); await t.click('#notifications-read'); await t.sleep(500); t.check('failed mark goes back', await badge() === '4' && (await t.js(`document.getElementById('toasts').innerText`)).includes('Couldn’t mark')); await t.js(`__mock.fail.clear()`);
  await t.click('#notifications-read'); await t.sleep(400); t.check('mark all read', await badge() === '0' && await t.js(`document.getElementById('notifications-read').disabled`));
  await t.click('#notifications-clear'); await t.sleep(500); await t.shot('n-clear'); await t.key('Escape', 'Escape', 27); await t.sleep(400); t.check('Esc keeps the history', await rows() === 10 && await calls('clear_notifications') === 0);
  await t.js(`__mock.fail.add('clear_notifications')`); await t.click('#notifications-clear'); await t.sleep(400); await t.click('dialog[open] .danger'); await t.sleep(400); t.check('failed clear keeps it', await rows() === 10); await t.js(`__mock.fail.clear()`);
  await t.click('#notifications-clear'); await t.sleep(400); await t.click('dialog[open] .danger'); await t.sleep(500); t.check('cleared', await rows() === 0 && /Nothing here yet/.test(await text('.notifications'))); await t.sleep(300); await t.shot('n-empty');
  await t.click('#notifications-settings'); await t.sleep(700); t.check('opens its settings', await t.js(`document.querySelector('[data-open]')?.dataset.open`) === 'notifications');

  await open('?fail=notifications'); t.check('failure explained', /Couldn’t load the history/.test(await text('.notifications'))); await t.shot('n-failed');
  await t.js(`__mock.emit('notification', { id: 'x3', ts: Date.now(), kind: 'person', mac: '2CAA8E000011', camera: 'Driveway', title: 'Person at Driveway', body: '', read: false })`); await t.sleep(300); t.check('new ones still show', await rows() === 1 && await t.js(`!!document.querySelector('.notifications .banner')`)); await t.shot('n-partial');
  await t.js(`__mock.fail.clear()`); await t.click('.notifications .banner .btn'); await t.sleep(500); t.check('try again', await rows() === 9);
  await open('?slow=notifications'); t.check('slow: placeholders', await t.js(`document.querySelectorAll('.notifications-wait .skeleton').length`) === 6); await t.shot('n-slow'); await t.sleep(3500); t.check('then the list', await rows() === 8);
  await t.js(`(async()=>{const c=__TAURI__.core.invoke;const s=structuredClone(__mock.settings());s.notifications.enabled=false;await c('set_settings',{settings:s})})()`); await t.sleep(300); t.check('says when notifications are off', /are off/.test(await text('.notifications')));
  await t.size(820, 560); await t.sleep(500); await t.shot('n-820'); t.check('fits at 820', await t.js(`(()=>{const b=document.querySelector('.view:not([hidden]) .ui-body');const h=document.querySelector('.view:not([hidden]) .head');return b.scrollWidth<=b.clientWidth&&h.scrollWidth<=h.clientWidth})()`));
  await t.js(`__mock.emit('notification', { id: 'x9', ts: Date.now(), kind: 'brand_new', mac: '', camera: '', title: 'Something new', body: '', read: true })`); await t.sleep(300); t.check('an unknown kind shows too', (await text('.notifications-row b')) === 'Something new');
  await open('?many=192'); t.check('200 rows', await rows() === 200, await rows()); const took = await t.js(`(()=>{const a=performance.now();document.getElementById('notifications-unread').click();return new Promise((r)=>requestAnimationFrame(()=>setTimeout(()=>r(Math.round(performance.now()-a)))))})()`); t.check('filters 200 quickly (dev build)', took < 400, took + ' ms');
};
