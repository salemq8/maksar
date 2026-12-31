// node live.mjs <port> <seconds>: what the meters, the devices and the delays say
const [port, seconds] = process.argv.slice(2);
const ws = new WebSocket(`ws://127.0.0.1:${port}/api/live`);
let n = 0, top = {}, last, low = [1e9, 1e9], high = [0, 0], drops = 0;
ws.onmessage = e => { last = JSON.parse(e.data); n++; for (const k of ['microphone', 'headphones', 'cable', 'gate', 'compressor']) top[k] = Math.max(top[k] ?? 0, last[k] ?? 0);
  if (last.states && !last.states.microphone.running) drops++;
  (last.delays ?? []).forEach((d, i) => { if (d) { low[i] = Math.min(low[i], d); high[i] = Math.max(high[i], d) } }) };
await new Promise(r => setTimeout(r, seconds * 1000));
console.log(n, 'messages', JSON.stringify(top)); console.log(JSON.stringify(last.states)); console.log('delay', low, high, 'not running', drops, 'breaks', last.breaks);
console.log(JSON.stringify(last.apps)); process.exit(0);
