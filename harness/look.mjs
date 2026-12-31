const accents = ['ryze', 'lamp', 'iris', 'mint', 'coral', 'sky', 'rose', 'rust', 'gold', 'lime', 'violet', 'silver'];
const themes = ['ryze', 'dark', 'rust', 'black', 'graphite', 'forest', 'ocean', 'plum', 'light', 'paper', 'frost'];
export default async (t) => {
  await t.size(1440, 900); await t.go(); await t.js('localStorage.clear()'); await t.go(); await t.sleep(700);
  const set = (theme, accent) => t.js(`__mock.setSettings({ appearance: { theme: '${theme}', accent: '${accent}' } })`);
  const audit = (where) => t.js(`(()=>{
    const cv=document.createElement('canvas').getContext('2d',{willReadFrequently:true}); const px=(c)=>{cv.clearRect(0,0,1,1);cv.fillStyle=c;cv.fillRect(0,0,1,1);const d=cv.getImageData(0,0,1,1).data;return [d[0],d[1],d[2],d[3]/255]};
    const over=(a,b)=>[0,1,2].map(i=>a[i]*a[3]+b[i]*(1-a[3])); const lum=(c)=>{const f=c.map(v=>{v/=255;return v<=.04045?v/12.92:((v+.055)/1.055)**2.4});return .2126*f[0]+.7152*f[1]+.0722*f[2]};
    const bad=new Map(); const walk=document.createTreeWalker(document.body,NodeFilter.SHOW_TEXT);
    while(walk.nextNode()){const n=walk.currentNode;const e=n.parentElement;if(!n.data.trim()||!e.checkVisibility({opacityProperty:true,visibilityProperty:true})||e.closest('.card,.screen,.player,.pick,.scene,svg,:disabled,[disabled]'))continue;
      const chain=[];for(let p=e;p;p=p.parentElement)chain.push(p);let bg=[255,255,255];for(const p of chain.reverse()){const s=getComputedStyle(p);if(s.backgroundImage.includes('gradient')&&p.matches('.btn.primary'))bg=over(px(getComputedStyle(p).getPropertyValue('--lamp')),bg);else bg=over(px(s.backgroundColor),bg);}
      const fg=over(px(getComputedStyle(e).color),bg);const [a,b]=[lum(fg),lum(bg)].sort((x,y)=>y-x);const r=(a+.05)/(b+.05);if(r<4.5)bad.set(e.className+'|'+n.data.trim().slice(0,24),r.toFixed(2));}
    return [...bad]})()`).then((bad) => t.check('contrast ' + where, !bad.length, JSON.stringify(bad)));
  for (const theme of themes) for (const accent of accents) { await set(theme, accent); await t.sleep(350); await audit(`${theme} ${accent} grid`); if (accent === 'lamp' || accent === theme) await t.shot(`l-${theme}-${accent}`); }
  await t.click('#view-new'); await t.sleep(600); for (let i = 0; i < 5; i++) { await t.click('#editor-others .editor-camera'); await t.sleep(60); } await t.click('#editor-cycle .switch'); await t.sleep(400); await t.click('#tiles .tile:nth-child(2) .editor-pin'); await t.sleep(200); await audit('light editor'); await t.shot('l-light-editor'); await t.key('Escape', 'Escape', 27); await t.sleep(400);
  for (const theme of ['light', 'dark']) { await set(theme, 'lamp'); await t.click('.card .cover'); await t.sleep(1800); await t.click('#shot'); await t.sleep(900); await audit(theme + ' camera'); await t.shot(`l-${theme}-camera`); await t.key('Escape', 'Escape', 27); await t.sleep(700); }
  await t.click('[data-screen=settings]'); await t.sleep(900);
  for (const theme of themes) { await set(theme, 'rust'); await t.sleep(350); await audit(theme + ' settings'); }
  await set('rust', 'rust'); await t.sleep(400); await t.shot('l-settings-rust'); await set('paper', 'lamp'); await t.sleep(400); await t.shot('l-settings-paper');
  await t.click('#nav-all'); await t.sleep(700);
  await set('system', 'sky'); await t.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'light' }] }); await t.sleep(400); t.check('system follows light', await t.js(`document.documentElement.dataset.theme`) === 'light');
  await t.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'dark' }] }); await t.sleep(400); t.check('system follows dark', await t.js(`document.documentElement.dataset.theme`) === 'dark');
  await set('light', 'lamp'); await t.size(820, 560); await t.sleep(700); const h = await t.js(`document.getElementById('side-list').clientHeight`); t.check('camera list usable at 820x560', h >= 150, h); t.check('sidebar fits', await t.js(`(()=>{const s=document.querySelector('.side');return s.scrollHeight<=s.clientHeight+1 && document.getElementById('signout').getBoundingClientRect().bottom<=innerHeight})()`)); await t.shot('l-small');
  await t.size(1200, 640); await t.sleep(700); const h2 = await t.js(`document.getElementById('side-list').clientHeight`); t.check('camera list usable at 1200x640', h2 >= 200, h2); await t.shot('l-short');
  await t.go('?login'); await set('light', 'lamp'); await t.sleep(2500); await audit('light sign in'); await t.shot('l-login');
};
