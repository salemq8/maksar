// node ui_test.mjs <url of one with --no-sound>: uses the interface with a real mouse and keyboard, and asks the program what it got
import {spawn} from 'node:child_process'; import fs from 'node:fs'; import os from 'node:os'; import path from 'node:path';
const url = process.argv[2], prof = fs.mkdtempSync(path.join(os.tmpdir(), 'maksar-')), PORT = 9400 + Math.floor(Math.random() * 500);
spawn('C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', ['--headless=new', '--remote-debugging-port=' + PORT, '--user-data-dir=' + prof, '--no-first-run', '--mute-audio', '--disable-backgrounding-occluded-windows', '--disable-renderer-backgrounding', '--disable-features=CalculateNativeWinOcclusion', 'about:blank'], {stdio: 'ignore'});
const sleep = ms => new Promise(r => setTimeout(r, ms));
let t; for (let i = 0; i < 60; i++) { try { t = (await (await fetch(`http://127.0.0.1:${PORT}/json`)).json()).find(x => x.type === 'page'); if (t) break } catch {} await sleep(200) }
const ws = new WebSocket(t.webSocketDebuggerUrl); await new Promise(r => ws.onopen = r);
let id = 0; const w = new Map(), errs = [];
ws.onmessage = e => { const m = JSON.parse(e.data); if (m.id) w.get(m.id)(m); else if (m.method === 'Page.screencastFrame') c('Page.screencastFrameAck', {sessionId: m.params.sessionId}); else if (m.method === 'Runtime.exceptionThrown') errs.push(m.params.exceptionDetails.exception?.description ?? m.params.exceptionDetails.text) };
const c = (method, params = {}) => new Promise(r => { w.set(++id, r); ws.send(JSON.stringify({id, method, params})) });
const ev = async x => { const r = (await c('Runtime.evaluate', {expression: x, returnByValue: true, awaitPromise: true})).result; if (r.exceptionDetails) errs.push('eval: ' + r.exceptionDetails.exception?.description); return r.result?.value };
await c('Runtime.enable'); await c('Page.enable'); await c('DOM.enable');
await c('Emulation.setDeviceMetricsOverride', {width: 1440, height: 900, deviceScaleFactor: 1, mobile: false});
// The page counts as hidden after a few seconds otherwise, and stops listening to the mouse
await c('Emulation.setFocusEmulationEnabled', {enabled: true});
// And it's only drawn once a second, unless somebody is watching
await c('Page.startScreencast', {format: 'jpeg', quality: 10, maxWidth: 160, maxHeight: 100});
await c('Page.navigate', {url});
for (let i = 0; i < 80; i++) { if (await ev(`document.querySelectorAll('#tabs button').length >= 8`)) break; await sleep(200) }
await sleep(500);
const box = s => ev(`(() => { const b = (${s}).getBoundingClientRect(); return {x: b.x + b.width / 2, y: b.y + b.height / 2, w: b.width, h: b.height} })()`), q = s => `document.querySelector(${JSON.stringify(s)})`, all = (s, i) => `document.querySelectorAll(${JSON.stringify(s)})[${i}]`;
const mouse = (type, x, y, more = {}) => c('Input.dispatchMouseEvent', {type, x, y, button: 'left', buttons: type === 'mouseReleased' ? 0 : 1, clickCount: 1, ...more});
const click = async s => { const b = await box(s); await mouse('mousePressed', b.x, b.y); await mouse('mouseReleased', b.x, b.y); await sleep(250) };
const drag = async (s, dy, dx = 0) => { const b = await box(s); await mouse('mousePressed', b.x, b.y); for (let i = 1; i <= 12; i++) { await mouse('mouseMoved', b.x + dx * i / 12, b.y + dy * i / 12); await sleep(12) } await mouse('mouseReleased', b.x + dx, b.y + dy); await sleep(350) };
const key = async k => { await c('Input.dispatchKeyEvent', {type: 'keyDown', key: k, code: k, windowsVirtualKeyCode: {ArrowUp: 38, ArrowDown: 40, Home: 36, End: 35, ' ': 32}[k]}); await c('Input.dispatchKeyEvent', {type: 'keyUp', key: k, code: k}); await sleep(200) };
const s = async () => (await (await fetch(url + 'api/state')).json()).settings;
let bad = 0; const check = (name, ok, ...more) => { if (!ok) bad++; console.log(ok ? 'ok  ' : 'FAIL', name, ...(ok ? [] : more)) };
const tab = name => click(`[...document.querySelectorAll('#tabs button')].find(b => b.textContent === '${name}')`);
const press = (name, where = '#page') => click(`[...document.querySelectorAll('${where} button')].find(b => b.textContent === ${JSON.stringify(name)})`);
const near = (a, b) => Math.abs(a - b) < 0.001;
const post = (what, body) => fetch(url + 'api/' + what, {method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify(body)});
await post('set', {'/mic/volume': 1, '/mic/muted': false, '/voice/pitch': 0, '/voice/enabled': false, '/voice/robot': false, '/voice/echo': 0, '/routing/headphones/mic': false, '/channels/2/volume': 0.5, '/bank': 0, '/faders': [0, 1, 3, 4], '/cough_toggle': false}); await sleep(700);
const text = s => ev(`(${s}).textContent`), hold = async (s, during) => { const b = await box(s); await mouse('mousePressed', b.x, b.y); await sleep(180); const r = await during(); await mouse('mouseReleased', b.x, b.y); await sleep(180); return r };
const live = () => new Promise(r => { const ws = new WebSocket(url.replace('http', 'ws') + 'api/live'); ws.onmessage = e => { const v = JSON.parse(e.data); if (v?.states) { ws.close(); r(v) } } });
let v, b;
// The mixer itself
const cap = await box(q('#strip0 .cap')), px = await ev(`document.getElementById('device').getScreenCTM().a`), travel = 147.28 * px;
await drag(q('#strip0 .cap'), travel / 2); v = (await s()).mic.volume; check('a fader follows the mouse', Math.abs(v - 0.5) < 0.03, v);
await sleep(300); b = await box(q('#strip0 .cap')); check('and is at the same place', Math.abs(b.y - cap.y - travel / 2) < 4, b, cap);
await mouse('mousePressed', cap.x, cap.y); await mouse('mouseReleased', cap.x, cap.y); await sleep(500); v = (await s()).mic.volume; check('a click on the groove', v > 0.95, v);
await ev(`${q('#strip0 .slide')}.focus()`); await key('Home'); check('the Home key', (await s()).mic.volume === 0); await key('ArrowUp'); check('the arrow key', near((await s()).mic.volume, 0.02), (await s()).mic.volume);
b = await box(q('#strip2 .cap')); await c('Input.dispatchMouseEvent', {type: 'mouseWheel', x: b.x, y: b.y, deltaX: 0, deltaY: -120}); await sleep(300); check('the wheel', near((await s()).channels[2].volume, 0.52), (await s()).channels[2].volume);
await click(q('#mute0')); check('mute', (await s()).mic.muted && await ev(`${q('#mute0')}.classList.contains('on')`)); await click(q('#mute0')); check('and back', !(await s()).mic.muted);
await drag(q('#knob-pitch'), -170 / 4 * px); v = (await s()).voice; check('a knob turns the pitch up, and the effects on', v.pitch >= 3 && v.enabled, v.pitch);
b = await box(q('#knob-pitch')); for (const n of [1, 2]) { await mouse('mousePressed', b.x, b.y, {clickCount: n}); await mouse('mouseReleased', b.x, b.y, {clickCount: n}) } await sleep(300); check('a double click sets it back', (await s()).voice.pitch === 0, (await s()).voice.pitch);
for (const name of ['robot', 'megaphone', 'hard_tune']) { await click(q('#' + name)); check(name, (await s()).voice[name]); await click(q('#' + name)); check(name + ' off', !(await s()).voice[name]) }
await click(q('#fx')); check('FX off', !(await s()).voice.enabled);
await click(q('#preset2')); v = (await s()).voice; check('a preset on the mixer', v.enabled && v.pitch === -4 && near(v.echo, 0.2) && v.echo_time === 500 && await ev(`${q('#preset2')}.classList.contains('on')`), v);
check('cough only while it is held', await hold(q('#cough'), async () => (await live()).cough) && !(await live()).cough);
await hold(q('#bleep'), async () => check('the bleep button lights up', await ev(`${q('#bleep')}.classList.contains('on')`)));
// The pages
await tab('Mixer'); await drag(`document.getElementById('/channels/1/volume')`, 60); v = (await s()).channels[1].volume; check('a slider follows the mouse', v > 0.2 && v < 0.35, v);
await ev(`(() => { const e = document.getElementById('/bleep').closest('.column').querySelector('.value'); e.focus(); e.value = '37'; e.blur(); e.dispatchEvent(new Event('change')) })()`); await sleep(250); check('a value is typed in', near((await s()).bleep, 0.37), (await s()).bleep);
await click(q('.page input[type=checkbox]')); check('hear myself', (await s()).routing.headphones.mic); await click(q('.page input[type=checkbox]'));
await tab('Configure'); await press('Fader 4'); await press('Game'); check('another channel on a fader', (await s()).faders[3] === 2 && await text(q('#strip3 .screen-text')) === 'Game', (await s()).faders);
await press('Toggle'); await click(q('#cough')); check('cough stays on', (await live()).cough); await click(q('#cough')); check('until the next time', !(await live()).cough); await press('Hold');
await tab('Effects'); await press('4: Higher'); v = (await s()).voice; check('a preset from the list', v.pitch === 4 && v.gender === 3 && v.echo === 0, v); await press('Arena'); check('a room', (await s()).voice.decay === 5);
await tab('Mic'); await drag(`document.getElementById('/equaliser/9')`, -40); v = (await s()).equaliser[9]; check('the equaliser', v > 2 && v < 7, v); await press('Reset'); check('and its reset', (await s()).equaliser[9] === 0);
for (const [i, name] of ['isolation', 'gate', 'compressor'].entries()) { v = (await s())[name].enabled; await click(all('.page input[type=checkbox]', i)); check(name + ' is switched', v !== (await s())[name].enabled); await click(all('.page input[type=checkbox]', i)); check('and back', v === (await s())[name].enabled) }
await drag(`document.getElementById('/gate/threshold')`, -30); v = (await s()).gate.threshold; check('the threshold of the gate', v > -45 && v < -35, v); await drag(`document.getElementById('/isolation/amount')`, 60); v = (await s()).isolation.amount; check('the amount of the isolation', v > 0.15 && v < 0.35, v);
b = await ev(`document.querySelectorAll('.column').length`); await click(all('.expander', 1)); check('more of the gate', await ev(`document.querySelectorAll('.column').length`) === b + 4); await click(all('.expander', 1));
await tab('Lighting'); await click(all('.swatch', 7)); check('a colour', (await s()).light === '#ff8a1f' && await ev(`getComputedStyle(${q('#strip0 .screen')}).fill`) === 'rgb(255, 138, 31)'); await click(all('.swatch', 0));
await tab('Configure'); await sleep(200); const row = await ev(`(() => { const r = [...document.querySelectorAll('tbody tr')].find(r => r.querySelector('th').textContent === 'discord') ?? document.querySelector('tbody tr'); if (!r) return; r.querySelectorAll('button')[1].id = 'cell'; return r.querySelector('th').textContent })()`);
if (row) { await click(q('#cell')); check('a program on another fader', (await s()).channels[1].apps.some(a => a.startsWith(row.slice(0, 4).toLowerCase())), row, (await s()).channels[1].apps) }
// The table: every cell is clicked once, and back
await tab('Routing'); const ins = ['mic', 'chat', 'music', 'game', 'console', 'line_in', 'system', 'samples'], outs = ['headphones', 'stream_mix', 'chat_mic', 'sampler', 'line_out'], wrong = [];
check('the names of the table', await ev(`[...document.querySelectorAll('.routing th')].map(e => e.textContent).join()`) === 'Inputs,Mic,Chat,Music,Game,Console,Line In,System,Samples,Outputs,Headphones,Stream Mix,Chat Mic,Sampler,Line Out');
check('one cell less than there could be', await ev(`document.querySelectorAll('.routing button').length`) === 39 && !(await ev(`document.querySelector('.routing [title="Chat to Chat Mic"]')`)));
const first = (await s()).routing;
for (const back of [false, true]) {
  let n = 0; for (const o of outs) for (const i of ins) { if (o === 'chat_mic' && i === 'chat') continue; const b = await box(all('.routing button', n++)); await mouse('mousePressed', b.x, b.y); await mouse('mouseReleased', b.x, b.y) }
  await sleep(400); const now = (await s()).routing; n = 0;
  for (const o of outs) for (const i of ins) { if (o === 'chat_mic' && i === 'chat') continue; if (now[o][i] !== (back ? first[o][i] : !first[o][i]) || await ev(`${all('.routing button', n++)}.getAttribute('aria-checked')`) !== String(now[o][i])) wrong.push(o + ' ' + i) }
}
check('every cell changes what it says, and back', !wrong.length, wrong);
await click(q('.routing [title="Mic to Headphones"]')); await tab('Mixer'); check('the same as hear myself', await ev(`${q('.page input[type=checkbox]')}.checked`)); await click(q('.page input[type=checkbox]')); check('in both ways', !(await s()).routing.headphones.mic);
await drag(`document.getElementById('/inputs/console/volume')`, 60); v = (await s()).inputs.console.volume; check('the console has a fader', v > 0.2 && v < 0.35, v);
await tab('Configure'); await press('Fader 3'); await press('Line In'); check('and the line in goes on the mixer', (await s()).faders[2] === 8 && await text(q('#strip2 .screen-text')) === 'Line In'); await click(q('#mute2')); check('where it is muted', (await s()).inputs.line_in.muted); await click(q('#mute2')); await press('Music');
await tab('Routing'); await click(q('.link')); const option = async (l, i) => click(`document.querySelectorAll('.list')[${l}].querySelectorAll('.option')[${i}]`); check('from there to the devices', await ev(`document.querySelector('#tabs [aria-selected=true]').textContent`) === 'System');
await option(0, 0); await option(2, 1); check('a microphone is chosen', !!(await s()).devices.microphone); await option(2, 0); check('and the one of Windows', (await s()).devices.microphone === null);
for (const [l, i, name] of [[0, 1, 'console'], [0, 2, 'line_in'], [1, 0, 'headphones'], [1, 1, 'stream'], [1, 2, 'cable'], [1, 3, 'line_out']]) { await option(l, i); await option(2, 1); v = (await s()).devices[name]; const shown = await ev(`document.querySelectorAll('.list')[${l}].querySelectorAll('.option')[${i}].lastChild.textContent === document.querySelectorAll('.list')[2].querySelectorAll('.option')[1].textContent`); await option(2, 0); check('a device for ' + name, v && shown && (await s()).devices[name] === null, v, shown) }
// Profiles
const names = async () => (await (await fetch(url + 'api/state')).json()).profiles;
await click(q('#save')); check('without a profile there is a question', await ev(`${q('#dialog')}.open`)); await c('Input.insertText', {text: 'My test'}); await click(q('#dialog-ok')); await sleep(300);
check('a profile is saved, and on', (await names()).includes('My test') && (await s()).profile === 'My test', await names()); await post('set', {'/voice/pitch': 7, '/gate/threshold': -22, '/mic/muted': true}); await sleep(500);
await press('My test', '#files'); await sleep(300); check('it is loaded', (await s()).voice.pitch === 4, (await s()).voice.pitch); check('and the gate stays as it is', (await s()).gate.threshold === -22 && (await s()).mic.muted);  await post('set', {'/mic/muted': false}); await sleep(300); await click(q('#save')); check('and saved without a question', await text(q('#save')) === 'Saved');
await click(all('.actions button', 1)); await c('Input.insertText', {text: 'Fresh'}); await click(q('#dialog-ok')); await sleep(300); check('a new one starts from the beginning', (await s()).profile === 'Fresh' && (await s()).voice.pitch === 0);
for (const name of ['Fresh', 'My test']) { await press(name, '#files'); await sleep(250); await click(all('.actions button', 3)); check('it asks before it deletes', await ev(`${q('#dialog')}.open`) && (await names()).includes(name)); await click(q('#dialog-ok')); await sleep(300); check('and deletes ' + name, !(await names()).includes(name)) }
check('names with a path are refused', !(await (await post('profile', {action: 'save', name: '../x'})).json()).ok);
// A pad: one second of a tone
await click(q('#bank1')); check('another bank', (await s()).bank === 1); await click(q('#pad3')); check('an empty pad opens its page', await ev(`document.querySelector('#tabs [aria-selected=true]').textContent`) === 'Sampler');
await press('Record'); await sleep(900); check('it records', await ev(`document.querySelector('.recording')?.textContent`) === 'Stop recording'); await press('Stop recording'); await sleep(600); check('and says that there was nothing', (await s()).pads[7].file === null && (await text(q('#message'))).startsWith('Nothing was recorded'), await text(q('#message')));
const n = 48000, wav = Buffer.alloc(44 + n * 2); wav.write('RIFF', 0); wav.writeUInt32LE(36 + n * 2, 4); wav.write('WAVEfmt ', 8); wav.writeUInt32LE(16, 16); wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22); wav.writeUInt32LE(48000, 24); wav.writeUInt32LE(96000, 28); wav.writeUInt16LE(2, 32); wav.writeUInt16LE(16, 34); wav.write('data', 36); wav.writeUInt32LE(n * 2, 40); for (let i = 0; i < n; i++) wav.writeInt16LE(Math.sin(i / 20) * 9000, 44 + i * 2);
const file = path.join(prof, 'Applause.wav'); fs.writeFileSync(file, wav);
const root = (await c('DOM.getDocument')).result.root.nodeId, input = (await c('DOM.querySelector', {nodeId: root, selector: '#file'})).result.nodeId;
await c('DOM.setFileInputFiles', {nodeId: input, files: [file]}); await sleep(900); check('a sound is put on it', (await s()).pads[7].name === 'Applause' && await text(q('#pad3 .label')) === 'Applause', (await s()).pads[7]);
fs.writeFileSync(path.join(prof, 'broken.wav'), 'nothing'); await c('DOM.setFileInputFiles', {nodeId: input, files: [path.join(prof, 'broken.wav')]}); await sleep(500); check('a broken file is refused, the old one stays', (await s()).pads[7].name === 'Applause' && !(await ev(`${q('#message')}.hidden`)), await text(q('#message')));
await click(`[...document.querySelectorAll('#file-tabs button')][1]`); check('it is in the list of samples', (await text(q('#files'))).includes('Applause')); await click(`[...document.querySelectorAll('#file-tabs button')][0]`);
await click(q('#clear')); await click(q('#pad3')); await sleep(200); check('clear and the pad', (await s()).pads[7].file === null && await text(q('#pad3 .label')) === '', (await s()).pads[7]);
await post('set', {'/mic/volume': 0.33}); await sleep(700); check('changes from elsewhere show up', await ev(`${q('#strip0 .slide')}.getAttribute('aria-valuetext')`) === 'Mic 33%', await ev(`${q('#strip0 .slide')}.getAttribute('aria-valuetext')`));
console.log(bad ? bad + ' failed' : 'all ok', 'errors:', [...new Set(errs)]);
c('Browser.close'); await sleep(700); try { fs.rmSync(prof, {recursive: true, force: true}) } catch {}
process.exit(0);
