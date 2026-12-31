// Search, keyboard, failures, slow and empty states of the settings.
export default async (t) => {
  const open = async (q = '') => { await t.go(q); await t.click('[data-screen=settings]'); await t.sleep(700); };
  const section = async (key) => { await t.click(`[data-section=${key}]`); await t.sleep(350); };
  const text = (sel) => t.js(`document.querySelector(${JSON.stringify(sel)})?.innerText ?? null`);
  const items = () => t.js(`[...document.querySelectorAll('[data-item]')].filter((e) => e.offsetWidth).map((e) => e.dataset.item)`);
  const focused = () => t.js(`document.activeElement.dataset.section ?? document.activeElement.id`);
  const toast = () => t.js(`document.getElementById('toasts').innerText`);
  await t.size(1280, 800); await t.go(); await t.js('localStorage.clear(); sessionStorage.clear()'); await open();

  await t.js(`document.activeElement.blur()`); await t.key('/', 'Slash', 191); t.check('/ focuses the search', await focused() === 'settings-search' && await t.js(`document.activeElement.value`) === '');
  await t.type('tray'); await t.sleep(300); t.check('finds by other words', JSON.stringify(await items()) === '["CloseToTray","MinimizeToTray"]', JSON.stringify(await items()));
  await t.key('Escape', 'Escape', 27); await t.sleep(200); t.check('Esc clears first', await t.js(`document.activeElement.id === 'settings-search' && document.activeElement.value === ''`));
  await t.key('Escape', 'Escape', 27); t.check('Esc again leaves the field', await focused() !== 'settings-search');
  await t.send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'f', code: 'KeyF', windowsVirtualKeyCode: 70, modifiers: 2 }); t.check('Ctrl+F too', await focused() === 'settings-search');
  await t.type('driveway'); await t.sleep(500); t.check('finds a camera', JSON.stringify(await items()) === '["CameraList","CameraAudio","CameraNotify","Diagnose"]' && await t.js(`[...document.querySelectorAll('.settings-cameras li')].filter((e) => e.offsetWidth).length`) === 4, JSON.stringify(await items())); await t.shot('e-search');
  await t.size(820, 560); await t.sleep(400); await t.shot('e-search-small'); await t.size(1280, 800);
  await t.js(`document.activeElement.select()`); await t.type('zebra'); await t.sleep(400); t.check('nothing found', /Nothing found/.test(await text('.settings-body'))); await t.shot('e-nothing');
  await t.click('.settings-body .btn'); await t.sleep(300); t.check('clear search', (await items()).includes('LaunchAtLogin'));
  await t.click('#settings-search'); await t.type('sound'); await t.sleep(400); await t.click('[data-section=video]'); await t.sleep(300);
  t.check('a section ends the search', await t.js(`document.getElementById('settings-search').value`) === '' && await t.js(`document.querySelectorAll('[data-open]').length`) === 1);

  await t.key('ArrowDown', 'ArrowDown', 40); await t.sleep(200); t.check('arrow down: next section', await focused() === 'audio' && await t.js(`document.querySelector('[data-open]').dataset.open`) === 'audio');
  await t.key('End', 'End', 35); await t.sleep(200); t.check('End: last section', await focused() === 'about'); await t.key('Home', 'Home', 36); await t.sleep(200); await t.shot('e-focus');
  await t.key('Tab', 'Tab', 9); t.check('Tab leaves the list', await t.js(`!!document.activeElement.closest('.settings-body')`), await t.js(`document.activeElement.outerHTML.slice(0,80)`));
  await t.key(' ', 'Space', 32); await t.sleep(300); t.check('Space flips a switch', await t.js(`__mock.settings().startup.launch_at_login`) === true);

  await t.js(`__mock.fail.add('set_settings')`); await t.click('[data-item=RestoreView] .switch'); await t.sleep(100); await t.sleep(400);
  t.check('failed save goes back and says so', await t.js(`document.querySelector('[data-item=RestoreView] .switch').getAttribute('aria-checked')`) === 'true' && (await toast()).includes('Couldn’t save that setting')); await t.shot('e-save-failed');
  await section('cameras'); await t.click('.settings-room'); await t.type('Attic'); await t.key('Enter', 'Enter', 13); await t.sleep(500); t.check('a room goes back too', await t.js(`document.querySelector('.settings-room').value`) === '');
  await section('audio'); await t.js(`document.querySelector('[data-item=Volume] input').focus()`); await t.key('ArrowLeft', 'ArrowLeft', 37); await t.sleep(500); t.check('a slider goes back too', await t.js(`document.querySelector('[data-item=Volume] input').value`) === '80');
  await section('recording'); await t.js(`(()=>{const s=document.querySelector('#settings-longest').querySelector?.('select')??document.querySelector('#settings-longest');s.value='30';s.dispatchEvent(new Event('change',{bubbles:true}))})()`); await t.sleep(500);
  t.check('a list goes back too', await t.js(`(document.querySelector('#settings-longest').querySelector('select')??document.querySelector('#settings-longest')).value`) === '0');

  await open('?fail=get_settings'); const sets = () => t.js(`__mock.calls.filter((c) => c[0] === 'set_settings').length`); await t.click('[data-item=RestoreView] .switch'); await t.sleep(400);
  t.check('settings that were never read are not overwritten', await sets() === 0 && (await toast()).includes('Nothing was changed') && await t.js(`document.querySelector('[data-item=RestoreView] .switch').getAttribute('aria-checked')`) === 'true');
  await t.js(`__mock.fail.clear()`); await t.click('[data-item=RestoreView] .switch'); await t.sleep(400); await t.click('[data-item=RestoreView] .switch'); await t.sleep(400); t.check('and saved once they were', await sets() === 1 && await t.js(`__mock.settings().startup.restore_view`) === false);
  await open('?fail=stats,app_info,audio_devices,library,pick_folder');
  await section('audio'); t.check('microphones fail', /Couldn’t list the microphones/.test(await text('.settings-body'))); await t.shot('e-mic');
  await section('storage'); t.check('stats fail', /Not available/.test(await text('.settings-body')));
  await t.js(`(()=>{const s=document.querySelector('#settings-limit').querySelector?.('select')??document.querySelector('#settings-limit');s.value='5';s.dispatchEvent(new Event('change',{bubbles:true}))})()`); await t.sleep(600); t.check('asks without a count', /oldest first/.test(await text('dialog[open] p') ?? '')); await t.click('dialog[open] .ghost'); await t.sleep(400);
  await section('recording'); await t.click('#settings-pick'); await t.sleep(400); t.check('folder dialog fails', (await toast()).includes('Couldn’t choose a folder') && !await t.js(`document.querySelector('#settings-pick').classList.contains('busy')`));
  await section('about'); t.check('about fails', await t.js(`document.querySelectorAll('.settings-body .banner').length`) === 2); await t.shot('e-about');
  await t.js(`__mock.fail.clear()`); await t.click('.settings-body .banner .btn'); await t.sleep(300); t.check('try again', /1\.0\.0/.test(await text('.settings-body')));

  await open('?slow=stats,app_info,audio_devices,diagnose&mic=none'); await section('storage'); t.check('slow stats: placeholder', await t.js(`!!document.querySelector('.settings-body .skeleton')`)); await t.shot('e-slow');
  await section('network'); await t.click('.settings-cameras .btn'); await t.sleep(200); await section('audio'); await t.sleep(4300); t.check('left during a check, no harm; no microphone', /No microphone found/.test(await text('.settings-body')));
  await open('?n=0'); await section('cameras'); t.check('no cameras', /No cameras yet/.test(await text('.settings-body'))); await t.shot('e-none');
  await section('network'); t.check('nothing to check', await t.js(`document.querySelector('#settings-check-all').disabled`));
  await t.go('?pick=cancel'); await t.click('[data-screen=settings]'); await t.sleep(600); await section('recording'); const before = await t.js(`__mock.calls.filter((c) => c[0] === 'set_settings').length`); await t.click('#settings-pick'); await t.sleep(600); t.check('cancelled folder changes nothing', await t.js(`__mock.calls.filter((c) => c[0] === 'set_settings').length`) === before);
};
