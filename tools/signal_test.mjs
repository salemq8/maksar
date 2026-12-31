// node signal_test.mjs <port of the real one> <port of one with --no-sound>
// Plays a very quiet tone on a pad, and asks Windows (through the other one) whether it really arrived at the devices
const [port, watcher] = process.argv.slice(2), sleep = ms => new Promise(r => setTimeout(r, ms));
const post = async (p, what, body) => (await fetch(`http://127.0.0.1:${p}/api/${what}`, {method: 'POST', headers: body instanceof Buffer ? {} : {'Content-Type': 'application/json'}, body: body instanceof Buffer ? body : JSON.stringify(body)})).json();
const watch = async (p, ms, pick) => { let top = 0; const ws = new WebSocket(`ws://127.0.0.1:${p}/api/live`); ws.onmessage = e => { const v = JSON.parse(e.data); if (v?.states) top = Math.max(top, pick(v)) }; await sleep(ms); ws.close(); return top };
const n = 48000 * 2, wav = Buffer.alloc(44 + n * 2); wav.write('RIFF', 0); wav.writeUInt32LE(36 + n * 2, 4); wav.write('WAVEfmt ', 8); wav.writeUInt32LE(16, 16); wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22); wav.writeUInt32LE(48000, 24); wav.writeUInt32LE(96000, 28); wav.writeUInt16LE(2, 32); wav.writeUInt16LE(16, 34); wav.write('data', 36); wav.writeUInt32LE(n * 2, 40);
for (let i = 0; i < n; i++) wav.writeInt16LE(Math.sin(i / 20) * 16000, 44 + i * 2);
await post(port, 'upload?pad=11&name=Tone.wav', wav); await post(port, 'set', {'/samples': 0.1, '/pads/11/volume': 0.6});
const before = await fetch(`http://127.0.0.1:${watcher}/api/state`).then(r => r.json()); await post(watcher, 'set', {'/channels/0/apps': ['maksar.exe']}); await sleep(1300);
const expected = 16000 / 32768 * (0.1 * 0.6) ** 2, quiet = await watch(watcher, 400, v => v.channels[0]);
await post(port, 'press', {name: 'play', value: 11}); const [own, windows] = await Promise.all([watch(port, 1500, v => Math.min(v.headphones, v.states.cable.running ? v.cable : 1)), watch(watcher, 1500, v => v.channels[0])]);
console.log(Math.abs(windows / expected - 1) < 0.15 && quiet < expected / 20 ? 'ok  ' : 'FAIL', 'expected', expected.toFixed(5), 'Windows got', windows.toFixed(5), 'before', quiet.toFixed(6), 'our meter', own.toFixed(5));
await post(port, 'press', {name: 'clear', value: 11}); await post(port, 'set', {'/samples': 0.8}); await post(watcher, 'set', {'/channels/0/apps': before.settings.channels[0].apps}); process.exit(0);
