// The dashboard: numbers, links, polling, errors, offline.
export default async (t) => {
  const calls = (name) => t.js(`__mock.calls.filter((c) => c[0] === '${name}').length`);
  const open = async (q = '') => { await t.go(q); await t.until(`!!document.querySelector('[data-screen=dashboard]')?.offsetWidth`); await t.sleep(700); await t.click('[data-screen=dashboard]'); await t.until(`!!document.querySelector('.dashboard')`); await t.sleep(900); };
  const back = async () => { await t.click('[data-screen=dashboard]'); await t.sleep(900); };
  const number = (key) => t.text(`[data-count=${key}] b`);
  await t.size(1280, 800); await open('?rooms');
  t.check('counts', [await number('all'), await number('online'), await number('offline'), await number('streaming')].join() === '6,5,1,3', [await number('all'), await number('online'), await number('offline'), await number('streaming')].join());
  t.check('trouble comes first', /Garage.*The camera stopped sending video/.test(await t.text('.dashboard-line')));
  t.check('health', /20 fps1\.\d Mbit\/s2560 × 144040 ms0/.test(await t.text('[data-h=live]')), await t.text('[data-h=live]'));
  await t.click('[data-count=offline]'); await t.sleep(200); t.check('a count filters', await t.js(`document.querySelectorAll('.dashboard-line').length`) === 1 && (await t.text('.dashboard-health h2')) === 'Offline cameras');
  await t.click('.dashboard-health .dashboard-more'); await t.sleep(200); t.check('show all', await t.js(`document.querySelectorAll('.dashboard-line').length`) === 6);
  t.check('events', await t.js(`document.querySelectorAll('.dashboard-events .dashboard-event').length`) === 6 && await t.js(`document.querySelectorAll('.dashboard-motion .dashboard-event').length`) === 5);
  t.check('event pictures', await t.until(`document.querySelectorAll('.dashboard-events img').length >= 3`));
  t.check('asks once for all cameras', await calls('search_events') === 1);
  // Polling
  const before = await calls('stats'); await t.sleep(6300); const after = await calls('stats'); t.check('reads about every 2 s', after - before >= 2 && after - before <= 4, after - before);
  t.check('lines are drawn', await t.js(`document.querySelectorAll('.dashboard-spark .line')[0].getAttribute('d').split('L').length`) >= 3);
  await t.hover('.dashboard-spark'); await t.sleep(200); t.check('pointing tells the value', /s ago/.test(await t.text('.dashboard-meter span')), await t.text('.dashboard-meter span'));
  await t.js(`__mock.statsfail = true`); await t.sleep(2600); t.check('failure keeps the old numbers', /Not up to date/.test(await t.text('.dashboard-system')) && /%/.test(await t.text('.dashboard-meter b')));
  await t.js(`__mock.statsfail = false`); await t.sleep(2600); t.check('and recovers', !/Not up to date/.test(await t.text('.dashboard-system')));
  // Recording
  await t.js(`__TAURI__.core.invoke('start_recording', { mac: '2CAA8E000000' })`); await t.sleep(700);
  t.check('running recording', /Front porch0?0:0\d/.test(await t.text('.dashboard-running')), await t.text('.dashboard-running'));
  await t.js(`document.querySelector('.dashboard-running').scrollIntoView()`); await t.sleep(200); await t.click('.dashboard-running .btn'); await t.sleep(900);
  t.check('stop', await calls('stop_recording') === 1 && /No camera is recording/.test(await t.text('.dashboard-recording')));
  // Links
  await t.js(`document.querySelector('.dashboard-shot').click()`); await t.sleep(1000); t.check('screenshot opens', /Screenshot ·/.test(await t.text('.library-viewer .titles p') ?? '')); await t.shot('l-still');
  await back(); await t.js(`document.querySelector('.dashboard-shots .dashboard-more').click()`); await t.sleep(900); t.check('all screenshots', await t.js(`document.querySelector('.library-chip[data-type=screenshot]').getAttribute('aria-pressed')`) === 'true');
  await back(); await t.js(`document.querySelector('[data-video]').click()`); await t.sleep(1000); t.check('saved video opens', await t.js(`!!document.querySelector('.library-player video[src]')`));
  await t.tap('Escape', 27); await t.sleep(300);
  await back(); await t.click('.dashboard-line'); await t.sleep(1000); t.check('camera opens', await t.js(`!!document.getElementById('detail-view')?.offsetWidth`));
  const still = await calls('stats'); await t.sleep(4500); t.check('no reading while closed', await calls('stats') === still);
  await t.tap('Escape', 27); await t.sleep(900); t.check('back to the dashboard', await t.js(`!!document.querySelector('.dashboard')`));
  await t.js(`document.querySelector('.dashboard-motion .dashboard-event').click()`); await t.sleep(1000); t.check('event opens its camera', await t.js(`!!document.getElementById('detail-view')?.offsetWidth`)); await t.tap('Escape', 27); await t.sleep(900);
  // Keyboard
  await t.js(`document.querySelector('[data-count=online]').focus()`); await t.key(' ', 'Space', 32); await t.sleep(200); t.check('space works a count', (await t.text('.dashboard-health h2')) === 'Online cameras');
  // Offline
  const asked = await calls('search_events'); await t.click('#offline'); await t.sleep(900);
  t.check('calm while offline', /come from the camera maker’s cloud/.test(await t.text('.dashboard-events')) && await calls('search_events') === asked); await t.js(`document.querySelector('.dashboard-events').scrollIntoView()`); await t.sleep(200); await t.shot('d-offline');
  await t.click('#offline'); t.check('and back', await t.until(`document.querySelectorAll('.dashboard-events .dashboard-event').length === 6`));
  // Trouble
  await open('?evfail&libfail'); t.check('events fail', /Session expired/.test(await t.text('.dashboard-events')) && /can’t be read/.test(await t.text('.dashboard-shots'))); await t.js(`document.querySelector('.dashboard-events').scrollIntoView()`); await t.sleep(200); await t.shot('d-errors');
  await open('?noev&empty'); t.check('quiet day', /Nothing happened/.test(await t.text('.dashboard-events')) && /show up here/.test(await t.text('.dashboard-shots')) && /Nothing yet/.test(await t.text('.dashboard-recording')));
  await open('?evlag=2500&liblag=2500'); t.check('skeletons', await t.js(`document.querySelectorAll('.dashboard .ui-skeleton').length`) > 8); await t.js(`document.querySelector('.dashboard-events').scrollIntoView()`); await t.sleep(200); await t.shot('d-wait');
  await open('?n=0'); t.check('no cameras', /no cameras on this account/.test(await t.text('.dashboard-health'))); await t.shot('d-none');
  await open('?nodisk'); await t.sleep(500); t.check('unknown disk space', /Unknown/.test(await t.text('.dashboard-system')), (await t.text('.dashboard-system')).slice(0, 120));
};
