// Is a click lost when a transition ends between its press and its release?
export default async (t) => {
  await t.size(1440, 900); await t.go(); await t.js('localStorage.clear()'); await t.go(); await t.sleep(900);
  const mode = () => t.js(`document.querySelector('.segments [aria-pressed=true]').dataset.mode`);
  const mouse = (type, x, y) => t.send('Input.dispatchMouseEvent', { type, x, y, button: 'left', clickCount: 1 });
  for (const gap of [0, 120, 600, 900]) {
    await t.js(`document.querySelector('[data-mode="all"]').click()`); await t.sleep(900);
    const [ox, oy] = await t.at('#offline'); const before = await t.js(`document.getElementById('offline').getAttribute('aria-checked')`);
    // A change between screens covers the whole page.
    await t.js(`document.querySelector('.card .cover').click()`); await t.sleep(90);
    const hit = await t.js(`document.elementFromPoint(${ox},${oy})?.tagName`);
    await mouse('mousePressed', ox, oy); await t.sleep(gap); await mouse('mouseReleased', ox, oy); await t.sleep(900);
    const after = await t.js(`document.getElementById('offline').getAttribute('aria-checked')`);
    t.check(`press during a transition, release ${gap} ms later`, before !== after, `pressed on ${hit}`);
    await t.js(`document.getElementById('back').click()`); await t.sleep(900);
  }
};
