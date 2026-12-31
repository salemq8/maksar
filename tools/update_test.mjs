// node update_test.mjs <Maksar.exe> <one built with MAKSAR_VERSION=0.1.9> <folder for the pictures>
// Plays GitHub, and presses the update button like a person would. The folder has a space and Arabic letters in its name.
import {spawn} from 'node:child_process'; import crypto from 'node:crypto'; import fs from 'node:fs'; import http from 'node:http'; import os from 'node:os'; import path from 'node:path';
const [now, next, out] = process.argv.slice(2), sleep = ms => new Promise(r => setTimeout(r, ms)), dir = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'mkup-')), 'مكسر جديد');
let bad = 0; const check = (name, ok, ...more) => { if (!ok) bad++; console.log(ok ? 'ok  ' : 'FAIL', name, ...(ok ? [] : more)) };
fs.mkdirSync(dir, {recursive: true}); fs.copyFileSync(now, dir + '/Maksar.exe');
const file = fs.readFileSync(next), hash = crypto.createHash('sha256').update(file).digest('hex'); let about = null, asked = 0;
const github = http.createServer((q, a) => { asked++; if (q.url === '/update.json' && about) a.end(JSON.stringify(about)); else if (q.url === '/Maksar.exe') a.end(file); else { a.statusCode = 404; a.end() } });
await new Promise(r => github.listen(0, '127.0.0.1', r));
const place = `http://127.0.0.1:${github.address().port}/`, port = 14760, url = `http://127.0.0.1:${port}/`, args = ['--no-sound', '--no-window', '--port', String(port), '--updates', place];
const state = async () => { try { return await (await fetch(url + 'api/state', {signal: AbortSignal.timeout(2000)})).json() } catch { return null } };
const until = async (what, ms = 20000) => { for (const t = Date.now(); Date.now() - t < ms; await sleep(60)) { const v = await what(); if (v) return v } return null };
const post = async (what, body) => (await fetch(url + 'api/' + what, {method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify(body)})).json();
const first = spawn(dir + '/Maksar.exe', args, {stdio: 'ignore'}); let ended = null; first.on('exit', c => ended = c ?? 'killed');
let s = await until(state); const old = s.program;
check('the isolation profile is there from the start', s.profiles.includes('Isolation'), s.profiles);
await post('update', {action: 'look'}); s = await until(async () => { const s = await state(); return s?.update.status === 'problem' && s });
check('without a file it says why', s?.update.problem.includes('404'), s?.update);
about = {version: old, file: 'Maksar.exe', sha256: hash}; await post('update', {action: 'look'}); check('the same version is the newest', await until(async () => (await state())?.update.status === 'newest'));
about = {version: '0.1.9', file: 'Maksar.exe', sha256: '0'.repeat(64), notes: ['First line', 'Second line']};

const prof = fs.mkdtempSync(path.join(os.tmpdir(), 'maksar-')), PORT = 9400 + Math.floor(Math.random() * 500);
spawn('C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', ['--headless=new', '--remote-debugging-port=' + PORT, '--user-data-dir=' + prof, '--no-first-run', '--mute-audio', 'about:blank'], {stdio: 'ignore'});
const t = await until(async () => { try { return (await (await fetch(`http://127.0.0.1:${PORT}/json`)).json()).find(x => x.type === 'page') } catch {} });
const ws = new WebSocket(t.webSocketDebuggerUrl); await new Promise(r => ws.onopen = r); let id = 0; const w = new Map(), errs = [];
ws.onmessage = e => { const m = JSON.parse(e.data); if (m.id) w.get(m.id)(m); else if (m.method === 'Runtime.exceptionThrown') errs.push(m.params.exceptionDetails.exception?.description) };
const c = (method, params = {}) => new Promise(r => { w.set(++id, r); ws.send(JSON.stringify({id, method, params})) }), ev = async x => (await c('Runtime.evaluate', {expression: x, returnByValue: true})).result?.result?.value;
const shot = async name => fs.writeFileSync(`${out}/${name}.jpg`, Buffer.from((await c('Page.captureScreenshot', {format: 'jpeg', quality: 90})).result.data, 'base64'));
const press = text => ev(`[...document.querySelectorAll('button')].find(b => b.offsetParent && b.textContent === ${JSON.stringify(text)})?.click()`), sees = text => ev(`document.body.innerText.includes(${JSON.stringify(text)})`);
await c('Runtime.enable'); await c('Page.enable'); await c('Emulation.setDeviceMetricsOverride', {width: 1440, height: 900, deviceScaleFactor: 1, mobile: false}); await c('Emulation.setFocusEmulationEnabled', {enabled: true}); await c('Page.navigate', {url});
await until(() => ev(`document.querySelector('#cover')?.hidden`)); check('the page is there', await ev(`document.querySelectorAll('#device *').length > 50`));

await press('Isolation'); await sleep(500); s = (await state()).settings;
check('the isolation profile sets the microphone', s.isolation.enabled && s.isolation.amount.toFixed(2) === '0.90' && s.gate.threshold === -52 && s.gate.range === 30 && s.profile === 'Isolation', s.isolation, s.gate);
await post('set', {'/gate/threshold': -44, '/voice/pitch': -5}); await sleep(200); await press('Save'); await sleep(400); await post('set', {'/gate/threshold': -70}); await post('profile', {action: 'load', name: 'Isolation'}); s = (await state()).settings;
check('it remembers what you change in it', s.gate.threshold === -44 && s.voice.pitch === -5, s.gate);
await post('profile', {action: 'new', name: 'Another'}); await post('set', {'/gate/threshold': -33}); await post('profile', {action: 'save', name: 'Another'}); await post('set', {'/gate/threshold': -61}); await post('profile', {action: 'load', name: 'Another'}); check('any other one leaves the gate alone', (await state()).settings.gate.threshold === -61);

await press('System'); await sleep(200); await ev(`[...document.querySelectorAll('#tabs button')].find(b => b.textContent === 'System').click()`); await sleep(300); await press('Check for updates');
check('it finds the new one', await until(() => sees('Version 0.1.9 is there.'))); await shot('update_there');
await ev(`document.querySelector('#update').click()`); await sleep(400); check('it asks first, and says what is new', await sees('First line') && await sees('Your settings stay')); await shot('update_asks');
await press('Update'); await until(async () => (await state())?.update.status === 'problem');
s = await state(); check('a damaged download is refused', s.program === old && s.update.problem.includes('damaged') && fs.readdirSync(dir).filter(f => f.endsWith('.exe')).length === 1, s.update, fs.readdirSync(dir));
about.sha256 = hash; await press('Check for updates'); await until(() => ev(`!document.querySelector('#update').hidden`)); await ev(`window.before = 1; document.querySelector('#update').click()`); await sleep(300); const t0 = Date.now(); await press('Update');
s = await until(async () => { const s = await state(); return s?.program === '0.1.9' && s }); check('the new version runs', !!s); console.log('     after', Date.now() - t0, 'ms');
check('the window came back by itself', await until(() => ev(`window.before === undefined && document.querySelector('#cover')?.hidden`)));
await ev(`[...document.querySelectorAll('#tabs button')].find(b => b.textContent === 'System').click()`); await sleep(400); check('and says which one it is', await sees('Version 0.1.9.')); await shot('update_done');
check('the settings are the same', s?.settings.gate.threshold === -61 && s.settings.voice.pitch === 0 && s.settings.profile === 'Another', s?.settings.profile); check('the old one has ended', ended === 0, ended);
await sleep(300); check('only one program is left in the folder', fs.readdirSync(dir).sort().join() === 'Maksar.exe,data', fs.readdirSync(dir)); check('no errors on the page', !errs.length, errs);
await post('quit', {}); const read = () => fs.readFileSync(dir + '/data/log.txt', 'utf8'), t1 = Date.now(); await until(() => read().trim().endsWith('Closed') && read().includes('Maksar 0.1.9'), 5000); console.log('     closed after', Date.now() - t1, 'ms'); const log = read(); check('the log has all of it', log.includes('Gets version 0.1.9') && log.trim().endsWith('Closed') && !log.includes('ended by somebody'), log);
c('Browser.close'); github.close(); await sleep(600); for (const d of [prof, path.dirname(dir)]) try { fs.rmSync(d, {recursive: true, force: true}) } catch {}
console.log(bad ? bad + ' failed' : 'all ok'); process.exit(bad ? 1 : 0);
