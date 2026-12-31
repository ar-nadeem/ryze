// The player's keys go on working after its sliders were dragged.
export default async (t) => {
  const v = (e) => t.js(`(()=>{const v=[...document.querySelectorAll('.player video')].find(v=>v.offsetWidth);return ${e}})()`);
  const rect = (sel) => t.js(`(()=>{const r=[...document.querySelectorAll(${JSON.stringify(sel)})].find(e=>e.offsetWidth).getBoundingClientRect();return [r.x,r.y+r.height/2,r.width]})()`);
  await t.size(1440, 900); await t.go(); await t.click('.card:nth-child(1) .cover'); await t.sleep(1500); await t.click('[data-do=mute]'); await t.sleep(200); await t.hover('.player-sound'); await t.sleep(500);
  let [x, y, w] = await rect('.player-sound input'); await t.drag([x + w * .8, y], [x + w * .3, y]); await t.sleep(300); const volume = await v('v.volume'); t.check('volume dragged', volume > .15 && volume < .5, volume);
  await t.key('ArrowUp'); await t.sleep(200); t.check('arrow up is louder', await v('v.volume') > volume); await t.key('m'); await t.sleep(200); t.check('M mutes', await v('v.muted')); await t.key(' ', 'Space', 32); await t.sleep(200); t.check('space pauses', await v('v.paused')); await t.shot('k-live');
  await t.click('[data-screen=library]'); await t.sleep(900); await t.js(`document.querySelector('.library-card[data-type=recording]').click()`); await t.until(`[...document.querySelectorAll('.library-player video')].some(v=>v.currentTime>.2)`); await t.hover('.library-player .player'); await t.sleep(300);
  [x, y, w] = await rect('.library-player .player-line input'); await t.drag([x + w * .1, y], [x + w * .5, y]); await t.sleep(400); const at = await v('v.currentTime'), length = await v('v.duration'); t.check('timeline dragged', Math.abs(at / length - .5) < .1, at / length);
  await t.key(' ', 'Space', 32); await t.sleep(300); t.check('space pauses the file', await v('v.paused')); const was = await v('v.currentTime'); await t.key('ArrowLeft'); await t.sleep(400); t.check('arrow goes back 5 s, still paused', Math.abs(was - 5 - await v('v.currentTime')) < .5 && await v('v.paused'), was - await v('v.currentTime'));
};
