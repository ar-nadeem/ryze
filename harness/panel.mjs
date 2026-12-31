export default async (t) => {
  const text = (s) => t.js(`document.querySelector('${s}')?.textContent`);
  await t.size(1440, 900); await t.go(); await t.js('localStorage.clear()'); await t.go(); await t.click('.card:nth-child(1) .cover'); await t.sleep(900);
  t.check('events first', await t.js(`!document.querySelector('.event-list').closest('.events').hidden`)); await t.click('[data-panel=lab]'); await t.sleep(300);
  t.check('panel gets the camera', await text('#lab-panel') === '2CAA8E000000'); t.check('events hidden', await t.js(`document.querySelector('.event-list').closest('.events').hidden`)); await t.shot('p-panel');
  await t.click('#side-list .side-cam:nth-of-type(2)'); await t.sleep(700); t.check('again for another camera', await text('#lab-panel') === '2CAA8E000011');
  await t.click('#offline'); await t.sleep(500); t.check('offline text', (await text('.ui-side-panel')).includes('Needs the internet')); await t.click('#offline'); await t.sleep(400);
  await t.click('[data-panel=events]'); await t.sleep(300); t.check('back to events', !(await text('#lab-panel'))); await t.size(820, 560); await t.sleep(500); await t.shot('p-panel-small');
};
