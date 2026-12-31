// The camera's settings.
export default async (t) => {
  await t.size(1440, 900); await t.go(); await t.js('localStorage.clear()'); await t.go(); await t.click('.card:nth-child(1) .cover'); await t.sleep(700); await t.click('[data-panel=controls]'); await t.sleep(900);
  const set = () => t.js(`__mock.calls.filter(c=>c[0]==='set_camera_control').at(-1)?.[1]`); const text = await t.js(`document.querySelector('.ui-side-panel').textContent`);
  t.check('all controls', ['Night vision', 'Spotlight', 'Motion tagging', 'Restart'].every((w) => text.includes(w))); t.check('unknown kind left out', !text.includes('newer backend')); await t.shot('c-panel');
  const row = async (label, sel) => { await t.js(`(()=>{const r=[...document.querySelectorAll('.controls-row')].find(r=>r.textContent.includes(${JSON.stringify(label)}));const e=r.querySelector(${JSON.stringify(sel)});e.scrollIntoView({block:'center'});e.click()})()`); await t.sleep(600); };
  await row('Mirror', 'button'); t.check('toggle', (await set())?.value === true);
};
