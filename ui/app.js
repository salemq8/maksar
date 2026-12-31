// The interface of Maksar. It keeps a copy of the settings, changes that right away, and tells the program about it after.

const $ = id => document.getElementById(id);

const fill = (element, props, children) => {
  for (const [name, value] of Object.entries(props)) {
    if (name.startsWith("on")) element.addEventListener(name.slice(2), value);
    else if (name in element && !(element instanceof SVGElement)) element[name] = value;
    else element.setAttribute(name, value);
  }
  element.append(...children.filter(c => c !== null && c !== undefined && c !== false));
  return element;
};
const make = (tag, props = {}, ...children) => fill(document.createElement(tag), props, children);
const draw = (tag, props = {}, ...children) => fill(document.createElementNS("http://www.w3.org/2000/svg", tag), props, children);

const ICONS = {
  save: "M6 3.5h10l4.5 4.5v10a2.5 2.5 0 0 1-2.5 2.5H6A2.5 2.5 0 0 1 3.5 18V6A2.5 2.5 0 0 1 6 3.5zM7.5 20.5v-6.5h9v6.5M8 3.5v4.2h6.5",
  create: "M13.5 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8.5zM13.5 3v5.5H19M12 12v5.5M9.25 14.75h5.5",
  copy: "M10.7 8.5h7.6a2.2 2.2 0 0 1 2.2 2.2v7.6a2.2 2.2 0 0 1-2.2 2.2h-7.6a2.2 2.2 0 0 1-2.2-2.2v-7.6a2.2 2.2 0 0 1 2.2-2.2zM5.7 15.5a2.2 2.2 0 0 1-2.2-2.2V5.7a2.2 2.2 0 0 1 2.2-2.2h7.6a2.2 2.2 0 0 1 2.2 2.2",
  remove: "M4 6.5h16M9 6.5V5a1.5 1.5 0 0 1 1.5-1.5h3A1.5 1.5 0 0 1 15 5v1.5M6 6.5l.8 12a2 2 0 0 0 2 2h6.4a2 2 0 0 0 2-2l.8-12M10 10.5v6M14 10.5v6",
  folder: "M3 7a2 2 0 0 1 2-2h3.8l2.2 2.5H19a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
  check: "M4.5 12.5l5 5 10-11",
  more: "M9.5 5.5L16 12l-6.5 6.5",
  less: "M14.5 5.5L8 12l6.5 6.5",
};
/** What's in a cell of the routing table */
const tick = () => draw("svg", {viewBox: "0 0 24 24", class: "tick-mark", "aria-hidden": true}, draw("circle", {cx: 12, cy: 12, r: 9.5}), draw("path", {d: "M7.8 12.4l2.9 2.9 5.5-6"}));
const icon = name => draw("svg", {viewBox: "0 0 24 24", class: "icon", "aria-hidden": true}, draw("path", {d: ICONS[name]}));

let state, live = {}, known = 0;
let tab = "Mixer", files = "Profiles", fader = 0, button = 0, port = "/devices/microphone", clearing = false;
const opened = {};

// ---------------------------------------------------------------- Talking to the program
async function call(path, body, raw) {
  let answer;
  try {
    const response = await fetch("/api/" + path, body === undefined ? {} :
      {method: "POST", headers: raw ? {} : {"Content-Type": "application/json"}, body: raw ? body : JSON.stringify(body)});
    answer = await response.json();
  } catch {
    say("Maksar isn't running anymore");
    throw new Error(path);
  }
  if (answer.error) say(answer.error);
  return answer;
}

const press = (name, value = 0) => call("press", {name, value: +value}).catch(() => {});

let hidden;
function say(text) {
  $("message").textContent = text;
  $("message").hidden = false;
  clearTimeout(hidden);
  hidden = setTimeout(() => $("message").hidden = true, 4000);
}

const get = path => path.slice(1).split("/").reduce((value, key) => value[key], state.settings);

let waiting = {}, sending = false;
function set(changes) {
  for (const [path, value] of Object.entries(changes)) {
    const keys = path.slice(1).split("/"), last = keys.pop();
    keys.reduce((v, key) => v[key], state.settings)[last] = value;
  }
  Object.assign(waiting, changes);
  update();
  send();
}

// One after the other, everything that changes in the meantime is sent together
async function send() {
  if (sending) return;
  sending = true;
  while (Object.keys(waiting).length) {
    const changes = waiting;
    waiting = {};
    const answer = await call("set", changes).catch(() => ({}));
    // Unless there was another change in between, there's nothing new for us
    known = answer.version === known + 1 ? answer.version : -1;
    await new Promise(done => setTimeout(done, 25));
  }
  sending = false;
}

const shape = () => JSON.stringify([state.devices, state.profiles]);

async function load() {
  const before = state && shape();
  state = await call("state");
  $("cover").hidden = true;
  known = state.version;
  // Everything that's in use stays the same element
  if (!before) drawMixer();
  if (shape() !== before) { openFiles(); openPage(); }
  update();
}

/** A question in the middle of the window. The answer is a name if there's a field for one. */
function ask(title, {text = "", name, ok = "OK"} = {}) {
  $("dialog-title").textContent = title;
  $("dialog-text").textContent = text;
  $("dialog-text").hidden = !text;
  $("dialog-name").hidden = name === undefined;
  $("dialog-name").value = name ?? "";
  $("dialog-ok").textContent = ok;
  $("dialog").returnValue = "";
  $("dialog").showModal();
  if (name !== undefined) $("dialog-name").select();
  return new Promise(done => $("dialog").addEventListener("close", () => {
    const yes = $("dialog").returnValue === "ok", answer = $("dialog-name").value.trim();
    done(yes && (name === undefined || answer) ? answer || true : null);
  }, {once: true}));
}

// ---------------------------------------------------------------- What the faders move
const clamp = (value, min, max) => Math.min(max, Math.max(min, value));
const percent = value => Math.round(value * 100) + "%";
const signed = value => (value > 0 ? "+" : "") + +value.toFixed(1);
/** From -54 dB to 0 dB */
const lit = level => clamp(1 + 20 * Math.log10(Math.max(level ?? 0, 1e-5)) / 54, 0, 1);

/** A channel nobody has moved so far is at the volume which is set in Windows */
function channelVolume(i) {
  const apps = (live.apps ?? []).filter(a => a.channel === i);
  return get(`/channels/${i}/volume`) ?? (apps.length ? Math.max(...apps.map(a => a.volume)) : 1);
}

const SOURCES = [
  {name: "Mic", path: "/mic/volume", muted: "/mic/muted", level: () => live.microphone},
  ...["Chat", "Game", "Music", "System"].map((name, i) => ({
    name, path: `/channels/${i}/volume`, muted: `/channels/${i}/muted`, level: () => live.channels?.[i], value: () => channelVolume(i),
  })),
  {name: "Samples", path: "/samples", muted: "/samples_muted", level: () => Math.max(...(live.pads ?? [0]))},
  {name: "Monitor", path: "/mic/monitor", on: "/routing/headphones/mic", level: () => live.headphones},
  ...[["Console", "console"], ["Line In", "line_in"]].map(([name, id]) => ({name, path: `/inputs/${id}/volume`, muted: `/inputs/${id}/muted`, level: () => live[id]})),
];
/** The order of the mixer: these are the numbers from above, without your own voice */
const ORDER = [0, 1, 3, 2, 7, 8, 4, 5];

// ---------------------------------------------------------------- Where the sound comes from, and where it goes
const INPUTS = [
  {id: "mic", name: "Mic", device: "/devices/microphone", always: true, port: "Microphone"}, {id: "chat", name: "Chat"}, {id: "music", name: "Music"}, {id: "game", name: "Game"},
  {id: "console", name: "Console", device: "/devices/console", note: "A console or another PC, by a capture card for example."},
  {id: "line_in", name: "Line In", device: "/devices/line_in", note: "Anything else that's plugged into this PC."}, {id: "system", name: "System"}, {id: "samples", name: "Samples"},
];
const OUTPUTS = [
  {id: "headphones", name: "Headphones", device: "/devices/headphones", always: true}, {id: "stream_mix", name: "Stream Mix", device: "/devices/stream", about: "OBS records this one."},
  {id: "chat_mic", name: "Chat Mic", device: "/devices/cable", about: "Discord and games use this one as the microphone."}, {id: "sampler", name: "Sampler"},
  {id: "line_out", name: "Line Out", device: "/devices/line_out", note: "Speakers, or whatever else should hear this."},
];
/** The ones which need a device */
const PORTS = [...INPUTS, ...OUTPUTS.map(p => ({...p, speaker: true}))].filter(p => p.device).map(p => ({...p, name: p.port ?? p.name}));
for (const source of SOURCES) {
  source.value ??= () => get(source.path);
  source.silent = () => source.on ? !get(source.on) : get(source.muted);
  source.toggle = () => set(source.on ? {[source.on]: !get(source.on)} : {[source.muted]: !get(source.muted)});
}

// ---------------------------------------------------------------- Voices and rooms to start from
const VOICES = {
  Advert: {pitch: -3, gender: -2, reverb: 0.12, decay: 0.8},
  Deep: {pitch: -5, gender: -4, reverb: 0.1, decay: 1.2},
  Trailer: {pitch: -4, gender: -3, reverb: 0.4, decay: 2.4, echo: 0.2, echo_time: 500, echo_feedback: 0.4},
  Higher: {pitch: 4, gender: 3},
  Radio: {megaphone: true},
  Hall: {reverb: 0.55, decay: 3.5},
};
const ROOMS = {Booth: 0.4, Room: 0.8, Studio: 1.2, Chapel: 2.4, Hall: 3.5, Arena: 5};
const ECHOES = {Slap: [90, 0.1], Short: [180, 0.25], Quarter: [320, 0.35], Long: [500, 0.4], Canyon: [750, 0.55]};
const COLOURS = ["#2fd3dc", "#2f6bff", "#0000ff", "#8b5cff", "#d13bff", "#ff3b8d", "#ff3b30", "#ff8a1f", "#ffc91f", "#5fe03a", "#22d98b", "#ffffff"];
const PADS = ["Top Left", "Top Right", "Bottom Left", "Bottom Right"];

const near = (a, b) => Math.abs(a - b) < 0.001;
const voiceOf = name => Object.entries({pitch: 0, gender: 0, reverb: 0, echo: 0, robot: false, megaphone: false, hard_tune: false, ...VOICES[name]});
const isVoice = name => get("/voice/enabled") && voiceOf(name).every(([key, value]) => near(get("/voice/" + key), value));
const setVoice = name => set(Object.fromEntries([["/voice/enabled", true], ...voiceOf(name).map(([key, value]) => ["/voice/" + key, value])]));
const toggleVoice = name => set({[`/voice/${name}`]: !(get("/voice/enabled") && get(`/voice/${name}`)), "/voice/enabled": true});
const pad = i => get("/bank") * 4 + i;

function playPad(i) {
  const at = pad(i);
  if (clearing) {
    clearing = false;
    if (get(`/pads/${at}`).file) press("clear", at);
    update();
  } else if (get(`/pads/${at}`).file) {
    press(live.pads?.[at] > 0 ? "stop" : "play", at);
  } else {
    // There's nothing on it so far, and this is where that's changed
    [button, tab] = [i, "Sampler"];
    openPage();
    update();
  }
}

// ---------------------------------------------------------------- The mixer itself
let held = false;

/** Makes a slider out of an element: it's dragged, scrolled over, or changed with the arrow keys */
function slider(element, {label, min, max, step, value, change, text, reset, length, jump}) {
  const move = to => {
    const rounded = clamp(Math.round(to / step) * step, min, max);
    if (!near(rounded, value())) change(+rounded.toFixed(4));
  };
  for (const [name, content] of Object.entries({tabindex: 0, role: "slider", "aria-label": label, "aria-valuemin": min, "aria-valuemax": max})) element.setAttribute(name, content);
  element.describe = () => {
    element.setAttribute("aria-valuenow", value());
    element.setAttribute("aria-valuetext", text(value()));
  };
  element.addEventListener("pointerdown", event => {
    if (event.button !== 0) return;
    element.setPointerCapture(event.pointerId);
    element.classList.add("held");
    held = true;
    jump?.(event, move);
    const from = value(), y = event.clientY, height = length();
    // Shift is for small changes
    const drag = e => move(from + (y - e.clientY) / height * (max - min) * (e.shiftKey ? 0.2 : 1));
    element.addEventListener("pointermove", drag);
    element.addEventListener("lostpointercapture", () => {
      element.removeEventListener("pointermove", drag);
      element.classList.remove("held");
      held = false;
    }, {once: true});
  });
  element.addEventListener("keydown", event => {
    const steps = {ArrowUp: 1, ArrowRight: 1, ArrowDown: -1, ArrowLeft: -1, PageUp: 5, PageDown: -5}[event.key];
    if (steps) move(value() + steps * Math.max(step, (max - min) / 50));
    else if (event.key === "Home") move(min);
    else if (event.key === "End") move(max);
    else return;
    event.preventDefault();
  });
  element.addEventListener("wheel", event => {
    event.preventDefault();
    move(value() - Math.sign(event.deltaY) * Math.max(step, (max - min) / 50));
  }, {passive: false});
  if (reset !== undefined) element.addEventListener("dblclick", () => change(reset));
}

const scale = () => $("device").getScreenCTM().a;
const words = (x, y, text, name = "label", more = {}) => draw("text", {x, y, class: name, ...more}, text);
const box = (x, y, width, height) => draw("rect", {x, y, width, height, rx: 2.5, class: "shape"});

/** A button on the mixer. It's either clicked, or does something for as long as it's down. */
function key(id, label, parts, {click, hold, refresh, live}) {
  const element = draw("g", {id, class: "press", role: "button", tabindex: 0, "aria-label": label}, ...parts);
  if (click) element.addEventListener("click", click);
  if (hold) {
    let down = false;
    const change = to => { if (down !== to) hold(down = to); };
    element.addEventListener("pointerdown", event => { if (event.button === 0) { element.setPointerCapture(event.pointerId); change(true); } });
    element.addEventListener("lostpointercapture", () => change(false));
    element.addEventListener("blur", () => change(false));
    element.addEventListener("keyup", () => change(false));
    element.addEventListener("keydown", event => { if (event.key === " " || event.key === "Enter") change(true); });
  } else {
    element.addEventListener("keydown", event => { if (event.key === " " || event.key === "Enter") { event.preventDefault(); click(); } });
  }
  element.show = on => { element.classList.toggle("on", on); element.setAttribute("aria-pressed", on); };
  element.refresh = refresh && (() => refresh(element));
  element.live = live && (() => live(element));
  return element;
}

const TOP = 106, BOTTOM = 253.28, CAP = 59.31;

function drawFader(i) {
  const x = 65.2 + 61 * i, source = () => SOURCES[get("/faders")[i]];
  const name = words(x, 80.5, "", "screen-text"), leds = [];
  for (let k = 0; k < 15; k++) for (const side of [-24.75, 13.75]) leds.push(draw("rect", {x: x + side, y: 282 - k * 10.7, width: 11, height: 7, class: "led"}));
  const cap = draw("g", {class: "cap"}, draw("rect", {x: x - 13.8, y: BOTTOM, width: 27.66, height: CAP, rx: 2.4, fill: "url(#metal)", stroke: "#1a1a1a"}),
    ...[9, 21, 38, 50].map(y => draw("rect", {x: x - 13.8, y: BOTTOM + y, width: 27.66, height: 0.8, fill: "rgb(0 0 0 / 0.3)"})),
    draw("rect", {x: x - 13.8, y: BOTTOM + 28.6, width: 27.66, height: 2, fill: "#f4f4f4"}));
  const slide = draw("g", {class: "slide"}, draw("rect", {x: x - 13.8, y: 104, width: 27.66, height: 212, fill: "transparent", class: "face"}),
    draw("rect", {x: x - 4, y: 124.5, width: 8, height: 172.5, rx: 4, class: "well"}), cap);
  slider(slide, {
    label: `Fader ${i + 1}`, min: 0, max: 1, step: 0.01, value: () => source().value(), text: value => `${source().name} ${percent(value)}`,
    change: value => set({[source().path]: value}), length: () => (BOTTOM - TOP) * scale(),
    // The groove takes the fader to where it was clicked
    jump: (event, move) => { if (!cap.contains(event.target)) move((slide.getBoundingClientRect().bottom - event.clientY - CAP / 2 * scale()) / ((BOTTOM - TOP) * scale())); },
  });
  const mute = key(`mute${i}`, `Mute fader ${i + 1}`, [box(x - 24.7, 342, 49.5, 28),
    draw("path", {class: "label", d: `M${x - 9} 353.500h3.500l5-4v13l-5-4h-3.500zM${x + 4} 353l6 6M${x + 10} 353l-6 6`})], {click: () => source().toggle(), refresh: e => e.show(source().silent())});
  const strip = draw("g", {id: `strip${i}`}, draw("rect", {x: x - 24.75, y: 59.32, width: 49.5, height: 29.18, class: "screen"}),
    words(x - 24.75 + 5, 69, i + 1, "screen-number"), name, ...leds, slide, mute);
  let level = 0, before = "";
  strip.refresh = () => {
    name.textContent = source().name;
    strip.classList.toggle("muted", source().silent());
    cap.style.transform = `translateY(${-source().value() * (BOTTOM - TOP)}px)`;
    slide.describe();
    before = "";
    strip.live();
  };
  strip.live = () => {
    // It goes up at once, and takes its time on the way down
    level = Math.max(source().silent() ? 0 : lit(source().level()), level - 0.05);
    const volume = Math.round(source().value() * 15), loud = Math.round(level * 15), now = `${volume} ${loud}`;
    if (now === before) return;
    before = now;
    leds.forEach((led, k) => led.setAttribute("class", "led" + (k >> 1 < loud ? " loud" : k >> 1 < volume ? " set" : "")));
  };
  return strip;
}

function drawKnob(x, y, {name, path, min, max, step, text, zero = min}) {
  const place = value => (value - min) / (max - min), value = () => get(path);
  const ticks = [...Array(13).keys()].map(k => {
    const angle = (225 - k * 22.5) * Math.PI / 180, [cos, sin] = [Math.cos(angle), -Math.sin(angle)];
    return draw("line", {x1: x + 23 * cos, y1: y + 23 * sin, x2: x + 29 * cos, y2: y + 29 * sin, class: "tick"});
  });
  const hand = draw("g", {class: "hand", style: `transform-origin: ${x}px ${y}px`}, draw("line", {x1: x, y1: y - 9.5, x2: x, y2: y - 16, stroke: "#fff", "stroke-width": 2.6, "stroke-linecap": "round"}));
  const element = draw("g", {class: "turn", id: "knob-" + name.toLowerCase()}, draw("circle", {cx: x, cy: y, r: 32, fill: "url(#base)", class: "face"}), ...ticks,
    draw("circle", {cx: x, cy: y, r: 19, fill: "#0a0a0a"}), draw("circle", {cx: x, cy: y, r: 17.5, fill: "url(#top)"}), hand);
  const shown = words(x, y + 43, name, "print");
  slider(element, {label: name, min, max, step, value, text, reset: zero, length: () => 170, change: v => set({[path]: v, "/voice/enabled": true})});
  element.refresh = () => {
    const [a, b] = [place(zero), place(value())].sort((p, q) => p - q);
    hand.style.transform = `rotate(${(place(value()) * 2 - 1) * 135}deg)`;
    ticks.forEach((tick, k) => tick.classList.toggle("lit", b > a + 0.001 && k / 12 >= a - 0.04 && k / 12 <= b + 0.04));
    shown.textContent = b > a + 0.001 ? `${name} ${text(value())}` : name;
    element.describe();
  };
  return draw("g", {}, element, shown);
}

function drawMixer() {
  const gradient = (id, ...stops) => draw("linearGradient", {id, x2: 0, y2: 1}, ...stops.map(([offset, colour]) => draw("stop", {offset, "stop-color": colour})));
  const edge = points => draw("polygon", {points, class: "edge"}), dark = points => draw("polygon", {points, fill: "#101012"});
  const plain = (x, y, height, text) => [box(x, y, 69, height), words(x + 34.5, y + height / 2 + 3.6, text)];
  // The pads are around the button in the middle
  const corner = (points, x, y) => [draw("polygon", {points, class: "shape"}), words(x, y, "", "label pad-name")];
  const drawPad = (i, points, x, y) => key(`pad${i}`, PADS[i], corner(points, x, y), {
    click: () => playPad(i),
    refresh: e => {
      const {file, name} = get(`/pads/${pad(i)}`);
      e.classList.toggle("empty", !file);
      e.lastChild.textContent = file ? name.length > 11 ? name.slice(0, 10) + "…" : name : "";
      e.setAttribute("aria-label", `${PADS[i]}: ${file ? name : "nothing"}`);
    },
    live: e => e.show(live.pads?.[pad(i)] > 0),
  });
  const parts = [
    draw("defs", {}, gradient("plate", [0, "#2b2b2e"], [0.5, "#1c1c1f"], [1, "#17171a"]), gradient("metal", [0, "#8f8f8f"], [0.45, "#6b6b6b"], [0.55, "#5b5b5b"], [1, "#777"]),
      gradient("base", [0, "#3a3a3a"], [0.43, "#282828"], [1, "#1d1d1d"]), gradient("top", [0, "#2a2a2a"], [1, "#454545"])),
    draw("polygon", {points: "41.99 422.23 0 386.24 0 44.98 41.99 0 637.48 0 681.73 44.98 681.73 386.24 637.48 422.23", fill: "#2f2f33"}),
    dark("637.48 410.26 637.48 422.23 41.99 422.23 41.99 410.26"), dark("660.72 399.75 681.73 386.24 681.73 373.51 660.72 392.98"), dark("0 386.24 19.48 399.76 19.48 392.98 0 373.51"),
    draw("polygon", {points: "9.61 49.01 47.08 12.23 635.84 12.23 672.6 49.01 672.6 363.98 635.84 400.74 47.08 400.74 9.61 363.98", fill: "url(#plate)"}),
    edge("558.72 377.97 559.5 377.97 569.98 388.49 618.72 388.49 618.72 389.24 569.24 389.24 558.72 378.76"), edge("558.72 241.5 559.5 241.5 569.98 231 638.21 231 638.21 230.18 569.24 230.24 558.72 240.74"),
    edge("294.72 377.97 294.72 378.76 304.5 389.24 546 389.24 555.74 378.76 555.74 377.97 554.98 377.97 545.25 388.49 305.24 388.49 295.48 377.97"),
    edge("292.84 375.74 293.6 375.74 293.6 242.99 303.72 233.23 303.72 232.52 302.98 232.52 292.84 242.24"), edge("554.98 241.5 545.25 231 306.74 231 306.74 230.24 546 230.24 555.74 240.74 555.74 241.5"),
    edge("292.84 45 293.6 45 293.6 218.28 303.72 227.99 303.72 228.76 302.98 228.76 292.84 218.99"), edge("64.49 388.49 281.22 388.49 290.98 377.97 291.71 377.97 291.71 378.76 281.98 389.24 64.49 389.24"),
    draw("polygon", {id: "area", class: "area"}),
    draw("text", {x: 460, y: 44, "font-size": 23, "letter-spacing": 2, "font-weight": 600, fill: "#8a8a8a"}, "MA", draw("tspan", {fill: "var(--light)"}, "K"), "SAR"),
    words(161, 384, "Mixer", "print"), words(460, 226, "Effects", "print"), words(460, 384, "Sampler", "print"),
    ...[0, 1, 2, 3].map(drawFader),
    ...Object.keys(VOICES).map((name, i) => key(`preset${i}`, name, [box(310.5, 45 + 29.3 * i, 36.5, 17), words(328.8, 57 + 29.3 * i, i + 1)], {click: () => setVoice(name), refresh: e => e.show(isVoice(name))})),
    draw("g", {id: "knobs"}, drawKnob(406.12, 86.2, {name: "Reverb", path: "/voice/reverb", min: 0, max: 1, step: 0.01, text: percent}),
      drawKnob(514.12, 86.2, {name: "Pitch", path: "/voice/pitch", min: -12, max: 12, step: 0.5, text: signed, zero: 0}),
      drawKnob(406.12, 174.2, {name: "Echo", path: "/voice/echo", min: 0, max: 1, step: 0.01, text: percent}),
      drawKnob(514.12, 174.2, {name: "Gender", path: "/voice/gender", min: -12, max: 12, step: 0.5, text: signed, zero: 0})),
    ...[["megaphone", "Megaphone", 45], ["robot", "Robot", 84.5], ["hard_tune", "Hardtune", 124]].map(([id, name, y]) =>
      key(id, name, plain(572, y, 26, name), {click: () => toggleVoice(id), refresh: e => e.show(get("/voice/enabled") && get("/voice/" + id))})),
    key("fx", "Effects", plain(572, 164, 41, "FX"), {click: () => set({"/voice/enabled": !get("/voice/enabled")}), refresh: e => e.show(get("/voice/enabled"))}),
    ...["A", "B", "C"].map((name, i) => key(`bank${i}`, `Bank ${name}`, [box(310.5, 252.5 + 39.4 * i, 36.5, 26.5), words(328.8, 269.6 + 39.4 * i, name)], {click: () => set({"/bank": i}), refresh: e => e.show(get("/bank") === i)})),
    drawPad(0, "377 243 452 243 452 273.700 417 273.700 417 298.500 377 298.500", 414, 261.5), drawPad(1, "466 243 541 243 541 298.500 501 298.500 501 273.700 466 273.700", 504, 261.5),
    drawPad(2, "377 313.500 417 313.500 417 338.300 452 338.300 452 369 377 369", 414, 357), drawPad(3, "501 313.500 541 313.500 541 369 466 369 466 338.300 501 338.300", 504, 357),
    key("clear", "Clear a pad", [box(432, 289, 54, 34), words(459, 309.6, "Clear")], {click: () => { clearing = !clearing; update(); }, refresh: e => e.show(clearing)}),
    key("bleep", "Bleep", plain(572, 243, 38, "!@#$?*"), {hold: down => { $("bleep").show(down); press("bleep", down); }}),
    key("cough", "Cough", [draw("path", {class: "shape", d: "M573.960 294h65.530c.960 0 1.730.780 1.730 1.730v50.750c0 .480-.200.940-.550 1.260l-22.940 21.520c-.320.300-.750.470-1.190.470h-42.590c-.960 0-1.730-.780-1.730-1.730v-72.270c0-.960.780-1.730 1.730-1.730z"}),
      draw("path", {class: "label", d: "M606 318a4.500 4.500 0 0 1 4.500 4.500v7a4.500 4.500 0 0 1-9 0v-7a4.500 4.500 0 0 1 4.500-4.500zM597 329.500a9 9 0 0 0 18 0M606 338.500v5M594 320l24 22"})],
      {}),
  ];
  $("device").replaceChildren(...parts);
  // How it works is a setting, and might change while it's there
  const cough = $("cough");
  let down = false;
  const push = to => {
    if (down === to) return;
    down = to;
    if (get("/cough_toggle")) { if (to) press("cough", !live.cough); } else press("cough", to);
  };
  cough.addEventListener("pointerdown", event => { if (event.button === 0) { cough.setPointerCapture(event.pointerId); push(true); } });
  for (const name of ["lostpointercapture", "blur", "keyup"]) cough.addEventListener(name, () => push(false));
  cough.addEventListener("keydown", event => { if (event.key === " " || event.key === "Enter") push(true); });
  cough.live = () => cough.show(!!live.cough);
}

/** What the page below is about, is a bit brighter */
function highlight() {
  const tabs = {
    Effects: () => {
      const i = Object.keys(VOICES).findIndex(isVoice), y = 39 + 29.3 * i;
      return i < 0 ? "364 22 638 22 656 39 656 230 364 230" : `364 22 638 22 656 39 656 230 364 230 364 ${y + 29} 294 ${y + 29} 294 ${y} 364 ${y}`;
    },
    Sampler: () => { const y = 246 + 39.4 * get("/bank"); return `364 231 546 231 556 241 556 378 546 389 364 389 364 ${y + 39} 294 ${y + 39} 294 ${y} 364 ${y}`; },
    Configure: () => { const x = 34.7 + 61 * fader; return `${x} 41 ${x + 61} 41 ${x + 61} 378 ${x} 378`; },
  };
  $("area").setAttribute("points", tabs[tab]?.() ?? "");
}

// ---------------------------------------------------------------- The parts of a page
/** Adds what marks the selected child, and moves it to there */
function glide(element, selector) {
  const marker = make("span", {className: "glide"});
  element.prepend(marker);
  let before = false;
  element.glide = () => {
    const target = element.querySelector(selector), there = !!target?.offsetWidth;
    marker.hidden = !there;
    if (there) {
      marker.style.transitionProperty = before ? "" : "none";
      marker.style.translate = `${target.offsetLeft}px ${target.offsetTop}px`;
      marker.style.width = target.offsetWidth + "px";
      marker.style.height = target.offsetHeight + "px";
      marker.getBoundingClientRect();
    }
    before = there;
  };
  return element;
}
addEventListener("resize", () => document.querySelectorAll(".tab-list, .list, .file-list").forEach(e => e.glide?.()));

function column({name, path, min = 0, max = 1, step = 0.01, text = percent, zero = min, value = () => get(path), change = v => set({[path]: v}), width, off, plain, level, open}) {
  // What's shown is in percent for everything which goes from 0 to 1
  const factor = text === percent ? 100 : 1, place = v => (v - min) / (max - min);
  const input = make("input", {type: "range", min, max, step, id: path, "aria-label": name, oninput: () => change(+input.value), ondblclick: () => change(zero)});
  const track = make("div", {className: "fader"}, level && make("u"), make("i"), make("b"), input);
  const hold = down => () => { held = down; track.classList.toggle("held", down); };
  input.addEventListener("pointerdown", hold(true));
  for (const name of ["pointerup", "pointercancel", "blur"]) input.addEventListener(name, hold(false));
  const shown = make("input", {className: "value", type: "text", "aria-label": name, onfocus: () => shown.select(), onkeydown: e => { if (e.key === "Enter") shown.blur(); }, onchange: () => {
    const typed = parseFloat(shown.value.replace(",", ".")) / factor;
    if (Number.isFinite(typed)) change(clamp(Math.round(typed / step) * step, min, max));
    shown.value = text(value());
  }});
  const element = make("div", {className: "column" + (plain ? " plain" : "")}, make("label", {htmlFor: path, textContent: name}), track, shown);
  if (width) element.style.setProperty("--width", width);
  track.style.setProperty("--zero", place(zero));
  // What's there at the moment is shown next to it, at the same scale
  let loud = 0;
  if (level) element.live = () => {
    loud = Math.max(clamp(place(level()), 0, 1), loud - 0.03);
    track.style.setProperty("--level", loud.toFixed(3));
    track.classList.toggle("open", !!open?.());
  };
  element.refresh = () => {
    const now = value();
    element.classList.toggle("off", !!off?.());
    if (document.activeElement !== input || !held) input.value = now;
    input.setAttribute("aria-valuetext", text(now));
    track.style.setProperty("--at", place(now));
    if (document.activeElement !== shown) shown.value = text(now);
  };
  return element;
}

/** Looks like a slider, and only shows something */
function meter(name, level, text, {width, loud} = {}) {
  const track = make("div", {className: "fader meter"}, make("i")), shown = make("div", {className: "value"});
  const element = make("div", {className: "column"}, make("label", {textContent: name}), track, shown);
  if (width) element.style.setProperty("--width", width);
  let now = 0;
  element.live = () => {
    now = Math.max(level(), now - 0.04);
    track.style.setProperty("--level", now.toFixed(3));
    track.classList.toggle("loud", !!loud?.());
    shown.textContent = text();
  };
  return element;
}

/** Options are {name, on, pick}, and `more` says something else about it */
function list(title, options, width) {
  const element = glide(make("div", {className: "list", role: "radiogroup", "aria-label": title}, make("h3", {textContent: title}),
    ...options.map(({name, pick, more}) => make("button", {className: "option", role: "radio", title: name, onclick: pick}, make("span", {textContent: name}), more && make("small")))), "[aria-checked=true]");
  if (width) element.style.setProperty("--width", width);
  const buttons = [...element.querySelectorAll(".option")];
  element.refresh = () => {
    buttons.forEach((b, i) => {
      b.setAttribute("aria-checked", !!options[i].on());
      if (options[i].more) b.title = `${options[i].name}: ${b.lastChild.textContent = options[i].more()}`;
    });
    element.glide();
  };
  return element;
}

function toggle(label, path, change) {
  const input = make("input", {type: "checkbox", "aria-label": label, onchange: () => change ? change() : set({[path]: input.checked})});
  input.refresh = () => input.checked = get(path);
  return input;
}
const line = (label, path, change) => make("label", {className: "switch"}, label, toggle(label, path, change));

/** A panel with a title. What's in `more` is only there once it's opened. */
function group(title, content, {right, more} = {}) {
  const element = make("section", {className: "group"}, make("div", {}, make("header", {}, make("h2", {textContent: title}), right), make("div", {className: "content"}, ...content, ...(more && opened[title] ? more : []))));
  if (more) element.append(make("button", {className: "expander", title: opened[title] ? "Less" : "More", "aria-label": `${opened[title] ? "Less" : "More"} of ${title}`, "aria-expanded": !!opened[title],
    onclick: () => { opened[title] = !opened[title]; openPage(); update(); }}, icon(opened[title] ? "less" : "more")));
  return element;
}

const row = (...groups) => make("div", {className: "row"}, ...groups);
const loudness = value => 20 * Math.log10(Math.max(value ?? 0, 1e-5));
const taken = value => (value >= 0.5 ? "-" : "") + Math.round(value ?? 0) + "dB";
const db = v => signed(v) + "dB", ms = v => Math.round(v) + "ms", level = v => v + "dB";
const of = (i, more) => column({name: SOURCES[i].name, path: SOURCES[i].path, value: SOURCES[i].value, off: SOURCES[i].silent, ...more});

/** Which fader each of the programs is on */
function programs() {
  const body = make("tbody"), empty = make("p", {className: "note", textContent: "Nothing is playing. Programs show up here once they make a sound."});
  const table = make("table", {}, make("thead", {}, make("tr", {}, make("th"), ...state.channels.map(name => make("th", {textContent: name})))), body);
  let before;
  table.live = () => {
    const apps = live.apps ?? [], now = JSON.stringify(apps.map(a => [a.name, a.channel, a.playing]));
    if (now === before) return;
    before = now;
    empty.hidden = !!apps.length;
    const focused = body.contains(document.activeElement) ? document.activeElement.title : null;
    body.replaceChildren(...apps.map(app => make("tr", {}, make("th", {className: app.playing ? "playing" : "", textContent: app.name === "windows" ? "Windows sounds" : app.name.replace(/\.exe$/, "")}),
      ...state.channels.map((name, i) => make("td", {}, make("button", {role: "radio", "aria-checked": app.channel === i, title: `${app.name.replace(/\.exe$/, "")} on ${name}`, onclick: () => assign(app.name, i)}, icon("check")))))));
    if (focused) [...body.querySelectorAll("button")].find(b => b.title === focused)?.focus();
  };
  return make("div", {className: "table"}, table, empty);
}

const PAGES = {
  Mic: () => {
    const gateOff = () => !get("/gate/enabled"), roomOff = () => !get("/isolation/enabled"), pressOff = () => !get("/compressor/enabled");
    return row(
      group("Mic setup", [column({name: "Gain", path: "/mic/gain", min: -20, max: 40, step: 0.5, text: db, zero: 0, width: "4.25rem"}),
        meter("Level", () => lit(live.microphone), () => live.microphone > 0.0005 ? Math.round(20 * Math.log10(live.microphone)) + "dB" : "–", {width: "4rem", loud: () => live.microphone > 0.95})],
        {more: [column({name: "De-ess", path: "/mic/de_esser", width: "4.75rem"}), make("div", {className: "stack", style: "--width: 8rem"}, line("Low cut", "/mic/low_cut"))]}),
      group("Isolation", [column({name: "Amount", path: "/isolation/amount", off: roomOff, width: "4.5rem"}),
        meter("Now", () => clamp((live.isolation ?? 0) / 50, 0, 1), () => taken(live.isolation), {width: "4rem"})], {right: toggle("Isolation", "/isolation/enabled")}),
      group("Gate", [column({name: "Threshold", path: "/gate/threshold", min: -80, max: -10, step: 1, text: level, off: gateOff, width: "6rem", level: () => loudness(live.gate_level), open: () => (live.gate ?? 0) < 6})], {right: toggle("Gate", "/gate/enabled"), more: [
        column({name: "Attack", path: "/gate/attack", min: 0.5, max: 100, step: 0.5, text: ms, off: gateOff}), column({name: "Release", path: "/gate/release", min: 20, max: 2000, step: 10, text: ms, off: gateOff}),
        column({name: "Lowers by", path: "/gate/range", min: 0, max: 80, step: 1, text: level, off: gateOff}), meter("Now", () => clamp((live.gate ?? 0) / 40, 0, 1), () => taken(live.gate))]}),
      group("Equaliser", state.frequencies.map((f, i) => column({name: f >= 1000 ? f / 1000 + "k" : String(f), path: `/equaliser/${i}`, min: -12, max: 12, step: 0.5, text: v => String(+v.toFixed(1)), zero: 0, width: "2.75rem", plain: true})), {
        right: make("button", {className: "small", textContent: "Reset", onclick: () => set(Object.fromEntries(state.frequencies.map((_, i) => [`/equaliser/${i}`, 0])))})}),
      group("Compressor", [column({name: "Threshold", path: "/compressor/threshold", min: -60, max: 0, step: 1, text: level, off: pressOff, width: "6rem"})], {right: toggle("Compressor", "/compressor/enabled"), more: [
        column({name: "Ratio", path: "/compressor/ratio", min: 1, max: 20, step: 0.1, text: v => v.toFixed(1) + ":1", off: pressOff}), column({name: "Attack", path: "/compressor/attack", min: 0.5, max: 100, step: 0.5, text: ms, off: pressOff}),
        column({name: "Release", path: "/compressor/release", min: 20, max: 1000, step: 10, text: ms, off: pressOff}), column({name: "Make-up", path: "/compressor/makeup", min: 0, max: 24, step: 0.5, text: db, off: pressOff}),
        meter("Now", () => clamp((live.compressor ?? 0) / 24, 0, 1), () => taken(live.compressor))]}));
  },

  Mixer: () => row(
    group("Inputs", ORDER.map(i => of(i, {width: "6.25rem"}))),
    group("Bleep", [column({name: "!@#$?*", path: "/bleep", width: "6.25rem"})]),
    group("Hear myself", [of(6, {name: "Volume", width: "8.5rem"})], {right: toggle("Hear myself", "/routing/headphones/mic")})),

  Configure: () => row(
    group("Faders", [list("Fader", [0, 1, 2, 3].map(i => ({name: `Fader ${i + 1}`, on: () => fader === i, pick: () => { fader = i; update(); }})), "8.5rem"),
      list("Channel", [...ORDER, 6].map(i => ({name: SOURCES[i].name, on: () => get("/faders")[fader] === i, pick: () => set({[`/faders/${fader}`]: i})})), "8.5rem")]),
    group("Programs", [programs()]),
    group("Cough button", [list("Behaviour", [["Hold", false], ["Toggle", true]].map(([name, value]) => ({name, on: () => get("/cough_toggle") === value, pick: () => { set({"/cough_toggle": value}); press("cough", false); }})), "9rem")])),

  Effects: () => row(
    group("Preset", [list("Voice", Object.keys(VOICES).map((name, i) => ({name: `${i + 1}: ${name}`, on: () => isVoice(name), pick: () => setVoice(name)})), "11rem")]),
    group("Reverb", [list("Style", Object.entries(ROOMS).map(([name, decay]) => ({name, on: () => near(get("/voice/decay"), decay), pick: () => set({"/voice/decay": decay})})), "10rem"), effect({name: "Amount", path: "/voice/reverb"})],
      {more: [effect({name: "Decay", path: "/voice/decay", min: 0.2, max: 6, step: 0.1, text: v => v.toFixed(1) + "s"})]}),
    group("Echo", [list("Style", Object.entries(ECHOES).map(([name, [time, feedback]]) => ({name, on: () => near(get("/voice/echo_time"), time) && near(get("/voice/echo_feedback"), feedback), pick: () => set({"/voice/echo_time": time, "/voice/echo_feedback": feedback})})), "10rem"),
      effect({name: "Amount", path: "/voice/echo"})], {more: [effect({name: "Time", path: "/voice/echo_time", min: 40, max: 1000, step: 10, text: ms}), effect({name: "Feedback", path: "/voice/echo_feedback", max: 0.85})]}),
    group("Pitch", [effect({name: "Amount", path: "/voice/pitch", min: -12, max: 12, step: 0.5, text: signed, zero: 0})]),
    group("Gender", [effect({name: "Amount", path: "/voice/gender", min: -12, max: 12, step: 0.5, text: signed, zero: 0})]),
    group("FX", [make("div", {className: "stack", style: "--width: 9.5rem"}, line("Effects", "/voice/enabled"), line("Megaphone", "/voice/megaphone"), line("Robot", "/voice/robot"), line("Hardtune", "/voice/hard_tune"))])),

  Sampler: () => {
    const path = () => `/pads/${pad(button)}`;
    const name = make("p", {className: "sample-name"}), choose = make("button", {className: "wide", onclick: () => $("file").click()});
    const play = make("button", {className: "wide", onclick: () => press(live.pads?.[pad(button)] > 0 ? "stop" : "play", pad(button))});
    const remove = make("button", {className: "wide", textContent: "Remove", onclick: () => press("clear", pad(button))});
    // It takes what's in the row of the sampler on the Routing page
    const mine = () => live.recording === pad(button), record = make("button", {className: "wide", onclick: () => press(mine() ? "finish" : "record", pad(button))});
    const stack = make("div", {className: "stack", style: "--width: 16rem",
      ondragover: event => event.preventDefault(), ondrop: event => { event.preventDefault(); if (event.dataTransfer.files[0]) upload(event.dataTransfer.files[0]); }},
      name, play, record, choose, remove, make("p", {className: "note", textContent: "WAV, MP3, OGG or FLAC, up to 10 minutes. You can also drop a file here."}));
    stack.refresh = () => {
      const {file, name: title} = get(path());
      name.textContent = file ? title : "There's no sound here yet";
      choose.textContent = file ? "Another sound" : "Choose a sound";
      play.disabled = remove.disabled = !file;
    };
    stack.live = () => {
      play.textContent = live.pads?.[pad(button)] > 0 ? "Stop" : "Play";
      record.textContent = mine() ? "Stop recording" : "Record";
      record.classList.toggle("recording", mine());
      record.disabled = Number.isInteger(live.recording) && !mine();
    };
    return row(
      group("Bank", [list("Bank", ["A", "B", "C"].map((name, i) => ({name, on: () => get("/bank") === i, pick: () => set({"/bank": i})}))), list("Button", PADS.map((name, i) => ({name, on: () => button === i, pick: () => { button = i; update(); }})))]),
      group("Sample", [stack, column({name: "Volume", path: "volume", value: () => get(path() + "/volume"), change: v => set({[path() + "/volume"]: v}), off: () => !get(path()).file})]));
  },

  Lighting: () => {
    const swatches = make("div", {className: "swatches", role: "radiogroup", "aria-label": "Colour"}, ...COLOURS.map(colour => {
      const element = make("button", {className: "swatch", role: "radio", "aria-label": colour, title: colour, onclick: () => set({"/light": colour})});
      element.style.setProperty("--colour", colour);
      element.refresh = () => element.setAttribute("aria-checked", get("/light") === colour);
      return element;
    }));
    const own = make("input", {type: "color", "aria-label": "Another colour", oninput: () => set({"/light": own.value})});
    own.refresh = () => own.value = get("/light");
    return row(group("Colour of the lights", [make("div", {}, swatches, make("label", {className: "switch"}, "Another colour", own))]));
  },

  Routing: () => {
    const cell = (output, input) => {
      const path = `/routing/${output.id}/${input.id}`;
      const element = make("button", {role: "checkbox", title: `${input.name} to ${output.name}`, "aria-label": `${input.name} to ${output.name}`, onclick: () => set({[path]: !get(path)})}, tick());
      element.refresh = () => element.setAttribute("aria-checked", get(path));
      return make("td", {}, element);
    };
    const connected = part => !part.device || get(part.device) || part.always, missing = parts => parts.filter(p => !connected(p)).map(p => p.name);
    const heading = (part, more) => {
      const element = make("th", {scope: "col", textContent: part.name, ...more});
      element.refresh = () => {
        element.classList.toggle("nothing", !connected(part));
        element.title = connected(part) ? "" : `Nothing is connected to ${part.name}`;
      };
      return element;
    };
    const table = make("table", {className: "routing"}, make("thead", {}, make("tr", {}, make("td", {colSpan: 2}), make("th", {className: "title", colSpan: INPUTS.length, textContent: "Inputs"})),
      make("tr", {}, make("td", {colSpan: 2}), ...INPUTS.map(input => heading(input)))),
      make("tbody", {}, ...OUTPUTS.map((output, i) => make("tr", {}, i === 0 && make("th", {className: "title rotated", rowSpan: OUTPUTS.length}, make("span", {textContent: "Outputs"})), heading(output, {scope: "row"}),
        // Nobody in a chat wants to hear themselves
        ...INPUTS.map(input => output.id === "chat_mic" && input.id === "chat" ? make("td") : cell(output, input))))));
    const note = make("p", {className: "note"});
    note.refresh = () => {
      const all = [...missing(OUTPUTS), ...missing(INPUTS)];
      note.hidden = !all.length;
      note.replaceChildren(`Nothing is connected to ${all.join(", ").replace(/, ([^,]*)$/, " and $1")} yet. `, make("button", {className: "link", textContent: "Choose the devices", onclick: () => open("System")}));
    };
    return row(group("Routing", [make("div", {}, table, note)]));
  },

  System: () => {
    const {microphones, speakers} = state.devices, main = list => `Windows: ${list.find(d => d.default)?.name ?? "none"}`, chosen = PORTS.find(p => p.device === port);
    const devices = p => p.speaker ? speakers : microphones, none = p => p.always ? main(devices(p)) : "Nothing";
    const named = p => get(p.device) ? devices(p).find(d => d.id === get(p.device))?.name ?? "Not connected" : none(p);
    const options = [{id: null, name: none(chosen)}, ...devices(chosen)];
    if (get(port) && !options.some(d => d.id === get(port))) options.push({id: get(port), name: "Not connected"});
    const choose = parts => parts.map(p => ({name: p.name, more: () => named(p), on: () => port === p.device, pick: () => { port = p.device; openPage(); update(); }}));
    const about = chosen.about && !speakers.some(d => /cable|vb-audio|voicemeeter/i.test(d.name)) ? [`${chosen.about} That takes a virtual cable, and there's none on this PC so far.`] : [chosen.about ? `${chosen.about} Choose a cable for that, and its other end over there.` : chosen.note ?? ""];
    return row(group("Devices", [list("Inputs", choose(PORTS.filter(p => !p.speaker)), "19rem"), list("Outputs", choose(PORTS.filter(p => p.speaker)), "19rem"),
      list(chosen.name, options.map(({id, name}) => ({name, on: () => (get(port) ?? null) === id, pick: () => set({[port]: id})})), "19rem")]),
      group("Maksar", [make("div", {className: "stack", style: "--width: 13rem"}, versions(), make("p", {className: "note"}, ...about), make("button", {className: "wide", textContent: "Close Maksar", onclick: async () => {
        if (!await ask("Close Maksar?", {text: "Other programs don't hear you anymore, and get their own volume back.", ok: "Close"})) return;
        await call("quit", {});
        document.body.replaceChildren(make("p", {className: "empty", textContent: "Maksar is closed."}));
      }}))]));
  },
};

const effect = more => column({off: () => !get("/voice/enabled"), change: v => set({[more.path]: v, "/voice/enabled": true}), ...more});

/** Programs which aren't on any list are part of the last channel */
function assign(app, channel) {
  set(Object.fromEntries(state.channels.map((_, i) => {
    const others = get(`/channels/${i}/apps`).filter(a => a !== app);
    return [`/channels/${i}/apps`, i === channel && i < state.channels.length - 1 ? [...others, app] : others];
  })));
}

async function upload(file) {
  if ((await call(`upload?pad=${pad(button)}&name=${encodeURIComponent(file.name)}`, file, true)).ok) await load();
}

$("file").addEventListener("change", event => {
  if (event.target.files[0]) upload(event.target.files[0]);
  event.target.value = "";
});

// ---------------------------------------------------------------- Profiles, samples and voices
async function profile(action, name) {
  if (!(await call("profile", {action, name})).ok) return false;
  await load();
  return true;
}

async function named(action, title) {
  const name = await ask(title, {name: ""});
  if (name) await profile(action, name);
}

const entry = (name, on, pick, more) => {
  const element = make("button", {className: "file", onclick: pick}, icon("check"), make("span", {textContent: name}), more && make("small", {textContent: more}));
  element.refresh = () => element.classList.toggle("on", !!on());
  return element;
};

const FILES = {
  Profiles: () => {
    const current = () => state.settings.profile, action = (name, title, click) => make("button", {title, "aria-label": title, onclick: click}, icon(name));
    const remove = action("remove", "Delete the profile", async () => {
      if (await ask(`Delete ${current()}?`, {text: "It can't be brought back.", ok: "Delete"})) await profile("delete", current());
    });
    remove.refresh = () => remove.disabled = !current();
    return [state.profiles.length ? glide(make("div", {className: "file-list"}, ...state.profiles.map(name => entry(name, () => current() === name, () => profile("load", name)))), ".on")
      : make("div", {className: "file-list"}, make("p", {className: "empty", textContent: "A profile remembers the voice, the faders, the routing and the lights. The gate and the isolation stay as they are, only the one called Isolation changes them."})),
      make("div", {className: "actions"}, action("save", "Save the profile", save), action("create", "A new profile", () => named("new", "New profile")), action("copy", "Copy the profile", () => named("save", "Copy as")), remove)];
  },
  Samples: () => {
    const element = make("div", {className: "file-list"});
    let before;
    element.refresh = () => {
      const now = JSON.stringify(state.settings.pads.map(p => p.file && p.name));
      if (now === before) return;
      before = now;
      const sounds = state.settings.pads.map((p, i) => p.file && entry(p.name, () => live.pads?.[i] > 0, () => press(live.pads?.[i] > 0 ? "stop" : "play", i), `${"ABC"[i >> 2]}, ${PADS[i % 4]}`)).filter(Boolean);
      element.replaceChildren(...(sounds.length ? sounds : [make("p", {className: "empty", textContent: "There are no sounds yet, they are added on the Sampler page."})]));
    };
    element.live = () => element.querySelectorAll(".file").forEach(e => e.refresh());
    return [element];
  },
  Presets: () => [glide(make("div", {className: "file-list"}, ...Object.keys(VOICES).map(name => entry(name, () => isVoice(name), () => setVoice(name)))), ".on")],
};

async function save() {
  const name = state.settings.profile;
  if (!name) return named("save", "Save as");
  if (!await profile("save", name)) return;
  $("save").classList.add("saved");
  $("save").textContent = "Saved";
  setTimeout(() => { $("save").classList.remove("saved"); $("save").textContent = "Save"; }, 1500);
}
$("save").onclick = save;
$("folder").append(icon("folder"));
$("folder").onclick = () => press("folder");

/** Tabs which are only made once, so the marked one is able to move */
function tabs(element, names, chosen, choose) {
  const buttons = names.map(name => make("button", {textContent: name, role: "tab", onclick: () => choose(name)}));
  element.append(...buttons);
  glide(element, "[aria-selected=true]");
  element.refresh = () => {
    buttons.forEach((b, i) => { b.setAttribute("aria-selected", names[i] === chosen()); b.tabIndex = names[i] === chosen() ? 0 : -1; });
    element.glide();
  };
  element.addEventListener("keydown", event => {
    const step = {ArrowRight: 1, ArrowLeft: -1}[event.key];
    if (!step) return;
    const next = (names.indexOf(chosen()) + step + names.length) % names.length;
    choose(names[next]);
    buttons[next].focus();
  });
}
const open = name => { tab = name; openPage(); update(); };
tabs($("tabs"), Object.keys(PAGES), () => tab, open);
tabs($("file-tabs"), Object.keys(FILES), () => files, name => { files = name; openFiles(); update(); });

const alive = root => root.querySelectorAll("*").forEach(element => element.live?.());
function openPage() { $("page").replaceChildren(PAGES[tab]()); alive($("page")); }
function openFiles() { $("files").replaceChildren(...FILES[files]()); alive($("files")); }

function update() {
  document.documentElement.style.setProperty("--light", state.settings.light);
  $("knobs").classList.toggle("off", !get("/voice/enabled"));
  document.querySelectorAll("#device *, .page *, .file-page *, .tab-list").forEach(element => element.refresh?.());
  document.querySelectorAll(".file-list").forEach(element => element.glide?.());
  $("profile").replaceChildren(...(state.settings.profile ? ["Profile ", make("b", {textContent: state.settings.profile})] : []));
  highlight();
  showUpdate();
}

/** A newer version is shown on every page, the rest of it is on the System page */
function showUpdate() {
  const {status, newest} = state.update;
  $("update").hidden = !["there", "loading"].includes(status);
  $("update").textContent = status === "loading" ? "Updating…" : `Update to ${newest?.version}`;
  $("update").disabled = status === "loading";
}
$("update").onclick = () => install();

async function install() {
  const {version, notes} = state.update.newest;
  if (await ask(`Update to ${version}?`, {text: [...notes, "Your settings stay. The sound is gone for a few seconds."].join("\n"), ok: "Update"})) await call("update", {action: "install"});
}

function versions() {
  const text = make("p", {className: "note"}), button = make("button", {className: "wide"});
  const element = make("div", {className: "versions"}, text, button);
  element.refresh = () => {
    const {status, newest, problem} = state.update;
    text.textContent = `Version ${state.program}. ` + ({looking: "Looking for a newer one…", newest: "It's the newest one.", there: `Version ${newest?.version} is there.`, loading: `Getting version ${newest?.version}…`, problem: `That didn't work: ${problem}.`}[status] ?? "");
    button.textContent = status === "there" ? `Update to ${newest.version}` : "Check for updates";
    button.disabled = status === "looking" || status === "loading";
    button.onclick = status === "there" ? install : () => call("update", {action: "look"});
  };
  return element;
}

function showStates() {
  const {microphone, headphones, cable} = live.states, [own, others] = live.delays;
  const wrong = PORTS.find(p => live.states[p.device.split("/")[2]].problem), problem = wrong && `${wrong.name}: ${live.states[wrong.device.split("/")[2]].problem}`, good = microphone.running && headphones.running;
  $("light").className = good && !problem ? "good" : problem ? "bad" : "";
  $("connected").textContent = problem ?? (good ? `${microphone.name} to ${headphones.name}` : "No microphone and headphones");
  $("delay").textContent = cable.running ? `${Math.round(others)} ms` : good ? `${Math.round(own)} ms, the Chat Mic isn't connected to anything yet` : "";
}

// Nobody would notice that the microphone is still off
addEventListener("blur", () => held = false);
addEventListener("pagehide", () => {
  for (const name of state?.settings.cough_toggle ? ["bleep"] : ["cough", "bleep"]) navigator.sendBeacon("/api/press", new Blob([JSON.stringify({name, value: 0})], {type: "application/json"}));
});

let lastStates, lost = false, told;
function connect() {
  const socket = new WebSocket(`ws://${location.host}/api/live`);
  socket.onmessage = async event => {
    live = JSON.parse(event.data);
    if (!live?.states) return;
    if (!state) await load();
    if (told !== undefined && told !== live.notice[0]) say(live.notice[1]);
    told = live.notice[0];
    document.querySelectorAll("#device *, .page *, .file-page *").forEach(element => element.live?.());
    const states = JSON.stringify([live.states, live.delays.map(Math.round)]);
    if (states !== lastStates) { lastStates = states; showStates(); }
    // Something was changed by another window, or by the program itself
    if (live.version > known && !held && !sending && !document.activeElement?.matches("input[type=text]")) await load();
  };
  // It might have been replaced by a newer one, which has a page of its own
  socket.onopen = () => { if (lost) location.reload(); };
  socket.onclose = () => {
    lost = true;
    if ($("cover")) {
      $("cover").textContent = state?.update.status === "loading" ? "Updating…" : "Maksar isn't running anymore.\nOpen Maksar.exe again, and this window comes back by itself.";
      $("cover").hidden = false;
    }
    setTimeout(connect, 1000);
  };
}
connect();
