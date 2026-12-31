// Start-up time, then memory while streaming. MINUTES=2 by default.
export default async (t) => {
  await t.send('Performance.enable'); await t.send('HeapProfiler.enable');
  const read = async () => {
    for (let i = 0; i < 2; i++) await t.send('HeapProfiler.collectGarbage');
    const m = Object.fromEntries((await t.send('Performance.getMetrics')).metrics.map((x) => [x.name, x.value]));
    const proto = await t.send('Runtime.evaluate', { expression: 'WebAssembly.Memory.prototype' });
    const all = await t.send('Runtime.queryObjects', { prototypeObjectId: proto.result.objectId });
    const wasm = await t.send('Runtime.callFunctionOn', { objectId: all.objects.objectId, functionDeclaration: 'function () { return [...this].reduce((n, m) => n + m.buffer.byteLength, 0); }', returnByValue: true });
    return { js: +(m.JSHeapUsedSize / 1e6).toFixed(2), wasm: +(wasm.result.value / 1e6).toFixed(2), nodes: m.Nodes, listeners: m.JSEventListeners, script: +m.ScriptDuration.toFixed(1), task: +m.TaskDuration.toFixed(1) };
  };
  await t.size(1440, 900);
  const times = [];
  for (let i = 0; i < 6; i++) {
    await t.send('Page.addScriptToEvaluateOnNewDocument', { source: i ? '' : `new MutationObserver((_, o) => { const s = document.getElementById('shell'); if (s && !s.hidden && document.querySelector('.card .cover')) { o.disconnect(); requestAnimationFrame(() => (window.__shown = performance.now())); } }).observe(document, { subtree: true, childList: true, attributes: true });` });
    await t.go(); times.push(Math.round(await t.js('window.__shown')));
  }
  console.log('ms from navigation to first cards:', times.join(' '));
  await t.sleep(4000); console.log('start ', JSON.stringify(await read()));
  for (let i = 1; i <= 4; i++) { await t.sleep((Number(process.env.MINUTES ?? 2) * 60000) / 4); console.log('quarter', i, JSON.stringify(await read())); }
  for (let i = 0; i < 25; i++) { await t.click('.card:nth-child(1) .cover'); await t.sleep(700); await t.key('Escape', 'Escape', 27); await t.sleep(600); if (i === 4) console.log('5 openings ', JSON.stringify(await read())); }
  await t.sleep(1500); console.log('25 openings', JSON.stringify(await read()));
};
