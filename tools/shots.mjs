// node shots.mjs <url> <out folder> <width>x<height>[@scale] [tab names, such as Voice,Apps] [js to run before the first picture]
// Takes a picture of every page in a browser without a window
import {spawn} from 'node:child_process'; import fs from 'node:fs'; import os from 'node:os'; import path from 'node:path';
const [url, out, size, only = '', js = ''] = process.argv.slice(2);
const [, W, H, scale] = size.match(/(\d+)x(\d+)(?:@([\d.]+))?/).map(x => Number(x ?? 1));
fs.mkdirSync(out, {recursive: true});
const prof = fs.mkdtempSync(path.join(os.tmpdir(), 'maksar-')), PORT = 9400 + Math.floor(Math.random() * 500);
spawn('C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', ['--headless=new', '--remote-debugging-port=' + PORT, '--user-data-dir=' + prof, '--no-first-run', '--mute-audio', '--disable-backgrounding-occluded-windows', '--disable-renderer-backgrounding', '--disable-features=CalculateNativeWinOcclusion', 'about:blank'], {stdio: 'ignore'});
const sleep = ms => new Promise(r => setTimeout(r, ms));
let t; for (let i = 0; i < 60; i++) { try { t = (await (await fetch(`http://127.0.0.1:${PORT}/json`)).json()).find(x => x.type === 'page'); if (t) break } catch {} await sleep(200) }
const ws = new WebSocket(t.webSocketDebuggerUrl); await new Promise(r => ws.onopen = r);
let id = 0; const w = new Map(), errs = [];
ws.onmessage = e => { const m = JSON.parse(e.data); if (m.id) w.get(m.id)(m); else if (m.method === 'Runtime.exceptionThrown') errs.push(m.params.exceptionDetails.exception?.description ?? m.params.exceptionDetails.text); else if (m.method === 'Runtime.consoleAPICalled' && ['error', 'warning'].includes(m.params.type)) errs.push(m.params.args.map(a => a.value ?? a.description).join(' ').slice(0, 300)) };
const c = (method, params = {}) => new Promise(r => { w.set(++id, r); ws.send(JSON.stringify({id, method, params})) });
const ev = async x => { const r = (await c('Runtime.evaluate', {expression: x, returnByValue: true, awaitPromise: true})).result; if (r.exceptionDetails) errs.push('eval: ' + r.exceptionDetails.exception?.description); return r.result?.value };
await c('Runtime.enable'); await c('Page.enable');
await c('Emulation.setDeviceMetricsOverride', {width: W, height: H, deviceScaleFactor: scale, mobile: false});
// The page counts as hidden after a few seconds otherwise, and stops listening to the mouse
await c('Emulation.setFocusEmulationEnabled', {enabled: true});
await c('Page.navigate', {url});
for (let i = 0; i < 80; i++) { if (await ev(`document.querySelectorAll('#tabs button').length >= 8`)) break; await sleep(200) }
await sleep(800);
if (js) { const r = await ev(js); if (r !== undefined && r !== null) console.log(JSON.stringify(r)); await sleep(500) }
const names = await ev(`[...document.querySelectorAll('#tabs button')].map(b => b.textContent)`);
for (const [i, name] of (names ?? []).entries()) {
  if (only && !only.split(',').includes(name)) continue;
  await ev(`document.querySelectorAll('#tabs button')[${i}].click()`); await sleep(500);
  const bad = await ev(`(() => { const bad = [], page = document.querySelector('.page');
    if (page.scrollHeight > page.clientHeight + 1) bad.push('scrolls down by ' + (page.scrollHeight - page.clientHeight));
    if (page.scrollWidth > page.clientWidth + 1) bad.push('scrolls sideways by ' + (page.scrollWidth - page.clientWidth));
    if (document.documentElement.scrollWidth > innerWidth || document.documentElement.scrollHeight > innerHeight) bad.push('the window scrolls');
    for (const e of document.querySelectorAll('body *')) { if (!e.offsetParent) continue;
      const own = [...e.childNodes].some(n => n.nodeType === 3 && n.textContent.trim()); if (own && (e.scrollWidth > e.clientWidth + 1 || e.scrollHeight > e.clientHeight + 2) && getComputedStyle(e).display !== 'inline') bad.push('cut: ' + e.textContent.trim().slice(0, 40)) } return bad })()`);
  if (bad?.length) console.log(name, bad);
  const r = await c('Page.captureScreenshot', {format: 'jpeg', quality: 90});
  fs.writeFileSync(`${out}/${i + 1}_${name.toLowerCase()}.jpg`, Buffer.from(r.result.data, 'base64'));
}
console.log(size, names?.length, 'pages, errors:', [...new Set(errs)]);
c('Browser.close'); await sleep(700); try { fs.rmSync(prof, {recursive: true, force: true}) } catch {}
process.exit(0);
