// node hammer.mjs <url>: many quick changes with live connections open, and how long the slowest answer takes
const url = process.argv[2], sockets = [1, 2, 3].map(() => new WebSocket(url.replace('http', 'ws') + 'api/live')); let live = 0; sockets.forEach(s => s.onmessage = () => live++);
const t0 = Date.now(), slow = []; let n = 0;
const one = async (what, body) => { const t = performance.now(); try { await (await fetch(url + 'api/' + what, {signal: AbortSignal.timeout(3000), ...(body ? {method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify(body)} : {})})).json(); n++; const d = performance.now() - t; if (d > 150) slow.push([what, Math.round(d), Date.now() - t0]) } catch (e) { slow.push([what, 'NO ANSWER ' + e.name, Date.now() - t0]) } };
const run = async k => { while (Date.now() - t0 < 6000) { await one('set', {'/mic/volume': Math.random()}); await one('state'); if (k === 0) await new Promise(r => setTimeout(r, 20)) } };
await Promise.all([0, 1, 2, 3].map(run));
// Everybody changes something else at the same time, and nothing may get lost
let lost = 0; for (let i = 0; i < 60; i++) { const v = (i + 1) / 100; await Promise.all(Array.from({length: 10}, (_, b) => one('set', {['/equaliser/' + b]: v}))); lost += (await (await fetch(url + 'api/state')).json()).settings.equaliser.filter(x => Math.abs(x - v) > 1e-4).length } console.log('lost changes:', lost); console.log(n, 'answers', live, 'live messages; slow or missing:', slow.length, JSON.stringify(slow.slice(0, 12))); process.exit(0);
