// Main paths of the settings screen.
export default async (t) => {
  const go = async (q = '') => { await t.go(q); await t.click('[data-screen=settings]'); await t.sleep(700); };
  const section = async (key) => { await t.click(`[data-section=${key}]`); await t.sleep(350); };
  const text = (sel) => t.js(`document.querySelector(${JSON.stringify(sel)})?.innerText ?? null`);
  const saved = (path) => t.js(`__mock.settings().${path}`);
  const flip = async (item) => { await t.js(`document.querySelector('[data-item=${item}] .switch').scrollIntoView({ block: 'center' })`); await t.click(`[data-item=${item}] .switch`); await t.sleep(250); };
  const pick = (sel, value) => t.js(`(()=>{const e=document.querySelector(${JSON.stringify(sel)});const s=e.querySelector('select')??e;s.value=${JSON.stringify(value)};s.dispatchEvent(new Event('change',{bubbles:true}))})()`);
  const fits = () => t.js(`(()=>{const b=document.querySelector('.settings-body');const r=b.getBoundingClientRect();return b.scrollWidth<=b.clientWidth&&[...b.querySelectorAll('*')].filter(e=>e.offsetWidth&&!e.closest('.ui-select,.settings-accent,.settings-theme,dialog,svg')).filter(e=>e.getBoundingClientRect().right>r.right+1).length===0})()`);
  await t.size(1280, 800); await t.go(); await t.js('localStorage.clear(); sessionStorage.clear()'); await go();
  const keys = await t.js(`[...document.querySelectorAll('[data-section]')].map((b) => b.dataset.section)`);
  t.check('12 sections, General first', keys.length === 12 && await t.js(`document.querySelector('[data-open]').dataset.open`) === 'general');

  await flip('CloseToTray'); t.check('a switch saves', await saved('startup.close_to_tray') === true);
  await section('appearance'); await t.shot('s-themes'); await t.click('.settings-theme:has([value=light])'); await t.sleep(300);
  t.check('theme saves and applies', await saved('appearance.theme') === 'light' && await t.js(`document.documentElement.dataset.theme`) === 'light');
  await t.click('.settings-theme:nth-child(1)'); await t.click('.settings-accent:has([value=iris])'); await t.sleep(300);
  t.check('accent saves', await saved('appearance.accent') === 'iris');
  await t.key('ArrowRight', 'ArrowRight', 39); await t.sleep(300);
  t.check('arrow keys move the accent', await saved('appearance.accent') === 'mint', await saved('appearance.accent'));
  await t.click('.settings-accent:nth-child(1)'); await flip('LessMotion'); t.check('less motion saves', await saved('appearance.reduce_motion')); await flip('LessMotion');

  await section('cameras');
  await t.click('.settings-cameras li:nth-child(1) .field'); await t.type('  Porch  '); await t.key('Enter', 'Enter', 13); await t.sleep(300);
  t.check('room saves, trimmed', await saved(`rooms['2CAA8E000000']`) === 'Porch' && await t.js(`document.querySelector('.settings-room').value`) === 'Porch');
  await pick('.settings-cameras li:nth-child(2) select', 'low'); await t.sleep(300);
  t.check('quality per camera saves', await saved(`video.quality_by_camera['2CAA8E000011']`) === 'low');
  await pick('.settings-cameras li:nth-child(2) select', ''); await t.sleep(300);
  t.check('default removes it', await saved(`video.quality_by_camera['2CAA8E000011']`) === undefined);

  await section('video'); await t.click('[data-item=Quality] [data-mode=balanced]'); await flip('OverlayTime');
  t.check('video saves', await saved('video.quality') === 'balanced' && await saved('video.overlay_time') === true);

  await section('audio'); await t.js(`document.querySelector('[data-item=Volume] input').focus()`); await t.key('ArrowLeft', 'ArrowLeft', 37); await t.sleep(300);
  t.check('volume with the keyboard', await saved('audio.volume') === 79 && await text('[data-item=Volume] output') === '79%');
  await t.click('.settings-cameras li:nth-child(1) .settings-mute'); await t.sleep(300);
  t.check('sound of one camera', JSON.stringify(await saved(`audio.by_camera['2CAA8E000000']`)) === '{"volume":79,"muted":false}');
  await t.click('.settings-cameras li:nth-child(1) .icon-btn:last-child'); await t.sleep(300);
  t.check('back to the general volume', await saved(`audio.by_camera['2CAA8E000000']`) === undefined);
  await pick('#settings-microphone', 'mic-2'); await t.sleep(300); t.check('microphone saves', await saved('audio.mic_id') === 'mic-2');

  await section('notifications'); await flip('DoNotDisturb');
  await t.js(`(()=>{const i=document.querySelector('.settings-time');i.value='21:30';i.dispatchEvent(new Event('change',{bubbles:true}))})()`); await t.sleep(300);
  t.check('quiet hours', JSON.stringify(await saved('notifications.dnd')) === '{"on":true,"from":"21:30","to":"07:00"}');
  t.check('says what it does', /^Quiet (from|until)/.test(await t.js(`document.querySelector('[data-item=DoNotDisturb] p').textContent`)));
  for (const [item, key] of Object.entries({ KindPerson: 'person', KindMotion: 'motion', KindSound: 'sound_event', KindAlarm: 'alarm', KindOffline: 'offline', KindOnline: 'online', KindConnection: 'connection_failed', KindRecording: 'recording_failed' })) {
    const before = await saved(`notifications.${key}`); await flip(item); t.check(`kind ${key}`, await saved(`notifications.${key}`) === !before);
  }
  await t.js(`document.querySelector('.settings-cameras .switch').scrollIntoView({ block: 'center' })`); await t.click('.settings-cameras li:nth-child(1) .switch'); await t.sleep(300);
  t.check('one camera off', JSON.stringify(await saved('notifications.muted_cameras')) === '["2CAA8E000000"]');
  await flip('NotifyEnabled'); t.check('the rest is disabled when off', await t.js(`document.querySelectorAll('[data-open=notifications] .switch:disabled').length`) === 16, await t.js(`document.querySelectorAll('[data-open=notifications] .switch:disabled').length`));

  await section('recording'); await t.click('#settings-pick'); await t.sleep(700);
  t.check('folder saves', (await saved('recording.folder')).startsWith('D:\\Cameras')); await t.shot('s-recording');
  await pick('#settings-longest', '30'); await t.sleep(200); t.check('length limit', await saved('recording.max_minutes') === 30);

  await section('storage'); await t.sleep(300);
  t.check('library and disk', /8\.8 GB[\s\S]*212 GB/.test(await text('.settings-figures')), await text('.settings-figures'));
  await pick('#settings-keep', '365'); await t.sleep(500);
  t.check('no question when nothing is too old', await saved('storage.keep_days') === 365 && !await t.js(`!!document.querySelector('dialog[open]')`));
  await pick('#settings-keep', '30'); await t.sleep(700);
  t.check('asks with a count', (await text('dialog[open] p')).startsWith('About 2 files'), await text('dialog[open] p')); await t.shot('s-storage-ask');
  await t.key('Escape', 'Escape', 27); await t.sleep(500);
  t.check('Esc keeps the old limit', await saved('storage.keep_days') === 365 && await t.js(`document.querySelector('#settings-keep select, select#settings-keep')?.value ?? document.querySelector('#settings-keep').querySelector('select').value`) === '365');
  await pick('#settings-limit', '5'); await t.sleep(700); await t.click('dialog[open] .danger'); await t.sleep(500);
  t.check('agreed: saves', await saved('storage.limit_gb') === 5 && await t.js(`!!document.querySelector('.settings-meter')`));

  await section('network'); await flip('LocalOnly'); t.check('local network only', await saved('network.offline') && await t.js(`document.getElementById('offline').getAttribute('aria-checked')`) === 'true'); await flip('LocalOnly');
  await t.click('.settings-cameras li:nth-child(1) .btn'); await t.sleep(700);
  t.check('check one camera', await t.js(`document.querySelectorAll('.settings-checks li').length`) === 4 && (await text('.settings-finding')) === 'No problems found');
  await t.click('#settings-check-all'); await t.sleep(200); await t.shot('s-network-busy'); await t.sleep(3300);
  t.check('check all, one of them fails', /1 problem found/.test(await text('.settings-body')) && /didn’t answer/.test(await text('.settings-body')));

  await section('performance'); await t.sleep(200); t.check('load', /12%[\s\S]*486 MB[\s\S]*3 of 6/.test(await text('.settings-figures')));
  await section('about'); t.check('version and updates', /1\.0\.0/.test(await text('.settings-body')) && /GitHub/.test(await text('.settings-body')));

  await section('audio'); await t.click('[data-reset=audio]'); await t.sleep(500); await t.shot('s-reset'); await t.click('dialog[open] .danger'); await t.sleep(500);
  t.check('reset one section', await saved('audio.volume') === 80 && await saved('audio.mic_id') === '' && await saved('storage.limit_gb') === 5);
  t.check('reset is disabled now', await t.js(`document.querySelector('[data-reset=audio]').disabled`));
  await t.click('.toast:last-child .btn'); await t.sleep(400); t.check('undo', await saved('audio.volume') === 79 && await saved('audio.mic_id') === 'mic-2');

  await t.click('#nav-all'); await t.sleep(600); await t.click('[data-screen=settings]'); await t.sleep(700);
  t.check('comes back to the same section', await t.js(`document.querySelector('[data-open]').dataset.open`) === 'audio');

  for (const [w, h] of [[1280, 800], [820, 560]]) {
    await t.size(w, h); await t.js(`document.querySelectorAll('.toast .icon-btn').forEach((b) => b.click())`); await t.sleep(600);
    for (const key of keys) { await section(key);  await t.sleep(250); t.check(`${key} fits at ${w}`, await fits()); await t.shot(`s-${w}-${key}`); }
  }
  await t.size(1280, 800); await section('appearance'); await t.click('.settings-theme:nth-child(2)'); await t.click('.settings-accent:nth-child(5)'); await t.sleep(400);
  for (const key of ['appearance', 'audio', 'network', 'shortcuts']) { await section(key); await t.sleep(200); await t.shot(`s-light-${key}`); }
  await t.click('[data-screen=notifications]'); await t.sleep(800); await t.shot('n-light');
};
