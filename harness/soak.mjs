// A long session: the clip in a loop, and then many cameras opened and closed.
export default async (t) => {
  await t.size(1440, 900); await t.go(); await t.js('localStorage.clear()'); await t.go(); await t.js('__mock.live.loop = true');
  await t.send('HeapProfiler.enable'); await t.send('Runtime.enable');
  const count = async (type) => { const { result } = await t.send('Runtime.evaluate', { expression: `${type}.prototype` }); const { objects } = await t.send('Runtime.queryObjects', { prototypeObjectId: result.objectId }); const r = await t.send('Runtime.callFunctionOn', { objectId: objects.objectId, functionDeclaration: 'function(){return this.length}', returnByValue: true }); await t.send('Runtime.releaseObject', { objectId: objects.objectId }); return r.result.value; };
  const measure = async () => { await t.send('HeapProfiler.collectGarbage'); const heap = (await t.send('Runtime.getHeapUsage')); const dom = await t.send('Memory.getDOMCounters');
    const v = await t.js(`(()=>{const v=document.querySelector('.screen video');const b=v.buffered;return {t:v.currentTime,from:b.length?b.start(0):0,to:b.length?b.end(b.length-1):0,holes:b.length,state:document.querySelector('.player').dataset.state,rate:v.playbackRate,drop:v.getVideoPlaybackQuality().droppedVideoFrames}})()`);
    return { mb: +(heap.usedSize / 1e6).toFixed(2), back: +((heap.backingStorageSize ?? 0) / 1e6).toFixed(1), nodes: dom.nodes, listeners: dom.jsEventListeners, ...v }; };
  const row = (r) => console.log(`  ${r.mb} MB heap, ${r.back} MB buffers, ${r.nodes} nodes, ${r.listeners} listeners, at ${r.t.toFixed(1)} s, kept ${(r.t - r.from).toFixed(1)} s, ahead ${(r.to - r.t).toFixed(2)} s, ${r.holes} range, ${r.state}, x${r.rate}, ${r.drop} dropped`);
  if (!globalThis.process.env.ONLY_OPEN) {
    await t.click('.card:nth-child(1) .cover'); await t.sleep(5000); const all = []; for (let i = 0; i < 9; i++) { const r = await measure(); all.push(r); row(r); await t.sleep(9000); }
    const last = all.at(-1); t.check('played through', last.t > 65 && all.every((r) => r.state === 'playing'), last.t); t.check('buffer stays small', all.every((r) => r.t - r.from < 32 && r.holes === 1)); t.check('close to live all along', all.every((r) => r.to - r.t < 1.6));
    t.check('memory flat', last.mb - all[1].mb < 1 && last.back - all[1].back < 6 && last.nodes - all[1].nodes < 60, `${all[1].mb} to ${last.mb} MB`); t.check('one connection', await t.js(`__mock.live.log.filter(l=>l[0]==='open').length`) === 1); await t.key('Escape', 'Escape', 27); await t.sleep(800);
  }
  const round = async (n) => { for (let i = 0; i < n; i++) { await t.click(`.card:nth-child(${[1, 2, 3, 6][i % 4]}) .cover`); await t.sleep(i % 3 ? 900 : 350); await t.key('Escape', 'Escape', 27); await t.sleep(500); } await t.sleep(600); return { ...(await measure()), videos: await count('HTMLVideoElement'), sources: await count('MediaSource'), buffers: await count('SourceBuffer') }; };
  const a = await round(4); const m = await round(20); const b = await round(20); console.log('  ', JSON.stringify([a, m, b].map(({ mb, back, nodes, listeners, videos, sources, buffers }) => ({ mb, back, nodes, listeners, videos, sources, buffers }))));
  t.check('everything closed', await t.js(`__mock.live.open.size`) === 0); t.check('no players left', b.videos === a.videos && b.sources <= 1 && b.buffers <= 1, `${b.videos} video elements, ${b.sources} sources`); t.check('nothing piles up', b.nodes - m.nodes < 50 && b.listeners - m.listeners < 20 && b.mb - m.mb < 1);
};
