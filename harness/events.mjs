export default async (t) => {
  await t.size(1440, 900); await t.go(); await t.click('.card:nth-child(1) .cover'); await t.sleep(2600);
  const row = (i) => `[...document.querySelectorAll('.event')][${i}]`;
  t.check('pictures load', await t.js(`document.querySelectorAll('.event .pic img').length`) >= 4);
  t.check('missing picture explained', (await t.js(`${row(1)}.querySelector('.pic').title`)).includes('no picture'));
  t.check('failed picture explained', (await t.js(`${row(3)}.querySelector('.pic').title`)).includes('couldn’t'));
  t.check('labels', await t.js(`${row(3)}.querySelector('b').textContent`) === 'Barking, Sound');
  await t.shot('ev-list');
  await t.click('.event .icon-btn'); await t.sleep(1800);
  t.check('clip plays in the app', await t.js(`(()=>{const v=document.querySelector('.event-clip video');return v&&v.videoWidth===640&&v.currentTime>0.3&&!v.error})()`));
  await t.shot('ev-clip');
  await t.click('.event .icon-btn'); await t.sleep(300);
  t.check('clip closes', await t.js(`!document.querySelector('.event-clip')`));
  await t.js(`${row(3)}.querySelector('.icon-btn').click()`); await t.sleep(700);
  t.check('clip failure is shown', (await t.js(`document.body.innerText`)).includes('This video is no longer available'));
};
