// node apps_test.mjs <port of the real one> <port of one with --no-sound>
// Moves a fader which only has a silent program of our own on it, and lets the other one look at what Windows says.
import {spawn} from 'node:child_process'; import fs from 'node:fs'; import os from 'node:os'; import path from 'node:path';
const [port, watcher] = process.argv.slice(2), sleep = ms => new Promise(r => setTimeout(r, ms));
const post = async (p, what, body) => (await fetch(`http://127.0.0.1:${p}/api/${what}`, {method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify(body)})).json();
const look = p => new Promise(r => { const ws = new WebSocket(`ws://127.0.0.1:${p}/api/live`); ws.onmessage = e => { const v = JSON.parse(e.data); if (v?.apps?.length) { ws.close(); r(v) } } });
const check = (name, ok, ...more) => console.log(ok ? 'ok  ' : 'FAIL', name, ...more);
// 60 seconds of nothing
const n = 48000 * 60 * 2, wav = Buffer.alloc(44 + n); wav.write('RIFF', 0); wav.writeUInt32LE(36 + n, 4); wav.write('WAVEfmt ', 8); wav.writeUInt32LE(16, 16); wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22); wav.writeUInt32LE(48000, 24); wav.writeUInt32LE(96000, 28); wav.writeUInt16LE(2, 32); wav.writeUInt16LE(16, 34); wav.write('data', 36); wav.writeUInt32LE(n, 40);
const file = path.join(os.tmpdir(), 'maksar-silence.wav'); fs.writeFileSync(file, wav);
const mine = spawn('powershell', ['-NoProfile', '-Command', `(New-Object Media.SoundPlayer '${file}').PlaySync()`], {stdio: 'ignore'});
await sleep(3500);
const others = async () => Object.fromEntries((await look(watcher)).apps.filter(a => a.name !== 'powershell.exe').map(a => [a.name, a.volume]));
const own = async () => (await look(watcher)).apps.find(a => a.name === 'powershell.exe')?.volume;
await post(port, 'set', {'/channels/0/volume': null, '/channels/0/apps': []}); await sleep(1500);
const before = await others(), first = await own();
check('our program is found', first !== undefined, first);
const state = await (await fetch(`http://127.0.0.1:${port}/api/state`)).json(), chat = state.settings.channels[0].apps;
check('assigned', (await post(port, 'set', {'/channels/0/apps': ['powershell.exe']})).ok);
await sleep(1500); check('nothing changes until the fader is moved', await own() === first);
await post(port, 'set', {'/channels/0/volume': 0.4}); await sleep(1600); check('the fader moves it', Math.abs(await own() - 0.4) < 0.01, await own());
await post(port, 'set', {'/channels/0/volume': 0.75}); await sleep(1600); check('and again', Math.abs(await own() - 0.75) < 0.01, await own());
await post(port, 'set', {'/channels/0/apps': []}); await sleep(1600); check('it gets its volume back on another fader', Math.abs(await own() - first) < 0.01, await own());
await post(port, 'set', {'/channels/0/apps': ['powershell.exe']}); await sleep(1600); check('changed once more', Math.abs(await own() - 0.75) < 0.01, await own());
await post(port, 'quit', {}); await sleep(2500);
check('it gets its volume back when Maksar is closed', Math.abs(await own() - first) < 0.01, await own());
const after = await others(); const changed = Object.keys(after).filter(n => n in before && before[n] !== after[n]).map(n => [n, before[n], after[n]]);
check('no other program was touched', !changed.length, changed, 'came:', Object.keys(after).filter(n => !(n in before)), 'went:', Object.keys(before).filter(n => !(n in after)));
mine.kill(); await sleep(300); fs.rmSync(file, {force: true}); process.exit(0);
