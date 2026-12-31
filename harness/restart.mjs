// Restarting a camera from its page.
export default async (t) => {
  const asked = () => t.js(`__mock.calls.filter((c) => c[0] === 'set_camera_control').map((c) => c[1])`);
  await t.size(1280, 800); await t.go(); await t.click('.card:nth-child(1) .cover'); await t.sleep(1000);
  await t.click('#restart'); await t.sleep(500); await t.shot('r-ask');
  t.check('asks first', await t.js(`document.querySelector('#restart-ask').open`) && (await asked()).length === 0);
  await t.click('#restart-ask [data-do=no]'); await t.sleep(400);
  t.check('no means no', (await asked()).length === 0);
  await t.click('#restart'); await t.sleep(500); await t.click('#restart-ask [data-do=yes]'); await t.sleep(700);
  const calls = await asked();
  t.check('restarts this camera', calls.length === 1 && calls[0].id === 'restart' && calls[0].mac === '2CAA8E000000', JSON.stringify(calls));
  t.check('says so', await t.js(`[...document.querySelectorAll('.toast')].some((e) => e.textContent.includes('is restarting'))`)); await t.shot('r-done');
  await t.size(820, 560); await t.sleep(500); await t.shot('r-small');
  t.check('fits a small window', await t.js(`(()=>{const e=document.querySelector('#detail-view .head');return e.scrollWidth<=e.clientWidth+1})()`));
};
