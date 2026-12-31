// node routing_test.mjs <port of the real one, with a new folder> <port of one with --no-sound> <its folder>
// Sends a program of our own, which plays a tone nobody hears, through the table. No other program is touched.
import {spawn} from 'node:child_process'; import fs from 'node:fs'; import os from 'node:os'; import path from 'node:path';
const [port, watcher, folder] = process.argv.slice(2), sleep = ms => new Promise(r => setTimeout(r, ms));
const post = async (what, body, p = port) => (await fetch(`http://127.0.0.1:${p}/api/${what}`, {method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify(body)})).json();
let bad = 0; const check = (name, ok, ...more) => { if (!ok) bad++; console.log(ok ? 'ok  ' : 'FAIL', name, ...more) };
const wave = (file, seconds, peak) => { const n = 48000 * seconds * 2, wav = Buffer.alloc(44 + n); wav.write('RIFF', 0); wav.writeUInt32LE(36 + n, 4); wav.write('WAVEfmt ', 8); wav.writeUInt32LE(16, 16); wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22); wav.writeUInt32LE(48000, 24); wav.writeUInt32LE(96000, 28); wav.writeUInt16LE(2, 32); wav.writeUInt16LE(16, 34); wav.write('data', 36); wav.writeUInt32LE(n, 40); for (let i = 0; i < n / 2; i++) wav.writeInt16LE(Math.round(Math.sin(i / 20) * peak), 44 + i * 2); fs.writeFileSync(file, wav) };
const TONE = 33 / 32768, file = path.join(os.tmpdir(), 'maksar-tone.wav'); wave(file, 60, 33);
const listen = p => { const o = {last: null, max: 0, min: 9}; const ws = new WebSocket(`ws://127.0.0.1:${p}/api/live`); ws.onmessage = e => { const v = JSON.parse(e.data); if (!v?.states) return; o.last = v; o.max = Math.max(o.max, v.stream); o.min = Math.min(o.min, v.stream) }; return o };
const live = listen(port), other = listen(watcher), about = (a, b, by = 0.12) => Math.abs(a - b) <= b * by + 2e-6;
const others = () => JSON.stringify((other.last?.apps ?? []).filter(a => a.name !== 'powershell.exe' && a.name !== 'maksar.exe').map(a => [a.name, a.volume]));
const range = async ms => { live.max = 0; live.min = 9; await sleep(ms); return [live.min, live.max] };
const state = await (await fetch(`http://127.0.0.1:${port}/api/state`)).json(), speaker = state.devices.speakers.find(d => d.default) ?? state.devices.speakers[0];
const none = o => Object.fromEntries(['mic', 'chat', 'music', 'game', 'console', 'line_in', 'system', 'samples'].map(i => [`/routing/${o}/${i}`, false]));
// The microphone is off all of the time, and everything but our program stays off the second output
await post('set', {'/mic/muted': true, ...none('stream_mix'), ...none('line_out'), ...none('chat_mic'), ...none('sampler'), '/routing/sampler/game': true, '/devices/stream': speaker.id, '/channels/1/apps': ['powershell.exe']});
await sleep(2500); const before = others();
let r = await range(500); check('nothing without our program', r[1] === 0, r);
const player = spawn('powershell', ['-NoProfile', '-Command', `(New-Object Media.SoundPlayer '${file}').PlaySync()`], {stdio: 'ignore'});
await sleep(3500); const original = other.last.apps.find(a => a.name === 'powershell.exe')?.volume; await post('set', {'/channels/1/volume': 1}); await sleep(300);
r = await range(500); check('not routed, so nothing', r[1] === 0, r);
await post('set', {'/routing/stream_mix/game': true}); await sleep(2500);
r = await range(2000); check('routed: the tone is there, as loud as it is', about(r[0], TONE) && about(r[1], TONE), r, TONE);
check('it runs', live.last.states.stream.running, live.last.states.stream.name);
await post('set', {'/channels/1/volume': 0.5}); await sleep(500); r = await range(500); check('the fader moves it there as well', about(r[1], TONE / 4), r, TONE / 4);
// Off the headphones, and still on the other one
live.max = 0; await post('set', {'/routing/headphones/game': false}); await sleep(900); const peak = live.max; r = await range(700);
const volume = async () => { await sleep(1100); return other.last.apps.find(a => a.name === 'powershell.exe')?.volume };
check('off the headphones it is turned down in Windows', Math.abs(await volume() - Math.sqrt(0.25 * 1e-4)) < 0.0005, await volume());
check('and is the same at the other output', about(r[0], TONE / 4) && about(r[1], TONE / 4), r); check('without a bang', peak < TONE / 4 * 1.2, peak);
await post('set', {'/channels/1/volume': 1}); await sleep(500); r = await range(500); check('the fader works like this too', about(r[1], TONE), r);
live.max = 0; await post('set', {'/routing/headphones/game': true}); await sleep(900); check('back on the headphones, without a bang', live.max < TONE * 1.2, live.max); r = await range(500); check('and the same as before', about(r[0], TONE) && about(r[1], TONE), r); check('its volume is back', Math.abs(await volume() - 1) < 0.001, await volume());
await post('set', {'/channels/1/muted': true}); await sleep(500); r = await range(400); check('mute', r[1] < 1e-7, r); await post('set', {'/channels/1/muted': false}); await sleep(500);
// The sampler gets it as well
await post('press', {name: 'record', value: 4}); await sleep(3000); check('it records', live.last.recording === 4, live.last.recording); await post('press', {name: 'finish', value: 0}); await sleep(700);
const pad = (await (await fetch(`http://127.0.0.1:${port}/api/state`)).json()).settings.pads[4]; let most = 0, frames = 0;
if (pad.file) { const b = fs.readFileSync(path.join(folder, 'sounds', pad.file)), at = b.indexOf('data') + 8; for (let i = at; i + 8 <= b.length; i += 8) { most = Math.max(most, Math.abs(b.readFloatLE(i))); frames++ } }
check('a pad has it now', pad.file === 'pad5.wav' && about(most, TONE) && frames / 48000 > 1.2 && frames / 48000 < 3.1, pad, most, frames / 48000);
// Another device to listen to, which isn't on any output
const source = state.devices.microphones.find(d => /stream mix/i.test(d.name)) ?? state.devices.microphones[0];
await post('set', {...none('sampler'), '/routing/headphones/console': false, '/devices/console': source.id}); await sleep(3500); check('a console', live.last.states.console.running && !live.last.states.console.problem, live.last.states.console, live.last.console);
await sleep(2000); const holes = live.last.breaks; await sleep(8000); check('no holes in 8 seconds', live.last.breaks[2] === holes[2], holes, live.last.breaks);
await post('set', {'/routing/stream_mix/game': false}); await sleep(400); r = await range(500); check('and off again', r[1] === 0, r);
await post('set', {'/channels/1/volume': 0.3, '/routing/headphones/game': false}); await sleep(600);
await post('quit', {}); await sleep(2000); check('it gets its volume back in the end', Math.abs(await volume() - original) < 0.001, await volume(), original);
const gone = JSON.parse(before).filter(([n, v]) => { const a = other.last.apps.find(a => a.name === n); return a && a.volume !== v }); check('no other program was touched', !gone.length, gone, JSON.parse(before).length + ' others');
player.kill(); await sleep(300); fs.rmSync(file, {force: true}); console.log(bad ? bad + ' failed' : 'all ok'); process.exit(0);
