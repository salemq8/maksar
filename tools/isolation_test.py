"""python isolation_test.py <Maksar.exe> <a clean voice.wav> <keys.wav> <folder for the results> [amounts]
Puts the noise of a room behind a clean voice, and measures how much of it is gone and what happened to the voice."""
import sys, json, subprocess, numpy as np
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from scipy.io import wavfile
from scipy.signal import resample_poly, butter, sosfilt
exe, voice, keys, folder = sys.argv[1:5]; amounts = [float(a) for a in sys.argv[5:]] or [0.5, 1.0]
folder = Path(folder); folder.mkdir(exist_ok=True)
def load(p):
    r, x = wavfile.read(p); x = x.astype(float) / (1 if x.dtype.kind == 'f' else np.iinfo(x.dtype).max)
    x = x.mean(1) if x.ndim > 1 else x
    return resample_poly(x, 48000, r) if r != 48000 else x
db = lambda p: 10 * np.log10(p + 1e-12)
clean = load(voice); clean = np.concatenate([np.zeros(96000), clean]); n = len(clean); t = np.arange(n) / 48000; rng = np.random.default_rng(1)
f = np.fft.rfftfreq(n, 1 / 48000)
def coloured(slope, low=30):
    s = np.fft.rfft(rng.normal(size=n)) * np.where(f > low, (np.maximum(f, low) / 1000) ** slope, 0); return np.fft.irfft(s, n)
unit = lambda x: x / np.sqrt((x ** 2).mean())
# Blades which pass by, a motor, and the air
fan = unit(coloured(-0.7) * (1 + 0.15 * np.sin(2 * np.pi * 7 * t))) + 0.5 * sum(np.sin(2 * np.pi * 50 * k * t + k) / k for k in (1, 2, 3, 4, 6))
air = unit(coloured(-0.4)); hiss = unit(coloured(0.0))
typing = load(keys); typing = np.tile(typing, n // len(typing) + 1)[:n]; typing = typing / np.abs(typing).max()
frame = 480; power = lambda x: (x[:len(x) // frame * frame].reshape(-1, frame) ** 2).mean(1)
p = power(clean); talking = db(p) > -45; near = np.convolve(talking, np.ones(61), 'same') > 0   # 300 ms around it isn't a pause
pause = ~near; pause[:100] = False
level = np.sqrt(p[talking].mean())
noises = {'none': 0 * t, 'fan 20 dB below': fan / np.sqrt((fan**2).mean()) * level * 0.1, 'fan 10 dB below': fan / np.sqrt((fan**2).mean()) * level * 10 ** -0.5, 'air conditioning 15 dB below': air * level * 10 ** -0.75,
  'hiss 25 dB below': hiss * level * 10 ** -1.25, 'keyboard': typing * level * 1.0, 'keyboard and fan': typing * level + fan / np.sqrt((fan**2).mean()) * level * 0.1}
def bands(x):
    w = np.hanning(1200); m = (len(x) - 1200) // 600; s = np.abs(np.fft.rfft(np.stack([x[i*600:i*600+1200] * w for i in range(m)]), axis=1)) ** 2
    e = 150 * 2 ** (np.arange(16) / 3); fr = np.fft.rfftfreq(1200, 1 / 48000)
    return np.sqrt(np.stack([s[:, (fr >= a) & (fr < a * 2 ** (1/3))].sum(1) for a in e], 1))
def stoi(c, y):  # how well it's understood, from 0 to 1 (Taal and others, 2010)
    C, Y = bands(c), bands(y); on = db((C ** 2).sum(1)); keep = on > on.max() - 40; C, Y = C[keep], Y[keep]; out = []
    for i in range(30, len(C), 4):
        a, b = C[i-30:i], Y[i-30:i]; b = b * np.sqrt((a**2).sum(0) / ((b**2).sum(0) + 1e-20)); b = np.minimum(b, a * (1 + 10 ** (15/20)))
        a, b = a - a.mean(0), b - b.mean(0); out.append(((a*b).sum(0) / (np.sqrt((a**2).sum(0) * (b**2).sum(0)) + 1e-20)).mean())
    return np.mean(out)
def job(a):
    (name, noise), amount = a; tag = name.replace(' ', '_') + f'_{amount}'; x = clean + noise
    wavfile.write(folder / f'{tag}_in.wav', 48000, x.astype('f4'))
    s = {'mic': {'low_cut': True}, 'isolation': {'enabled': amount > 0, 'amount': amount}, 'gate': {'enabled': False}, 'compressor': {'enabled': False}}
    (folder / f'{tag}.json').write_text(json.dumps(s)); subprocess.run([exe, '--render', str(folder / f'{tag}_in.wav'), str(folder / f'{tag}.wav'), str(folder / f'{tag}.json')], check=True, capture_output=True)
    y = load(folder / f'{tag}.wav'); late = 72 + (512 if amount > 0 else 0); y = np.concatenate([y[late:], np.zeros(late)])
    hp = np.vstack([butter(2, 80, 'high', fs=48000, output='sos')] * 2); c = sosfilt(hp, clean); xx = sosfilt(hp, x)
    pn, py, pc = power(xx - c), power(y), power(c); sdr = lambda y: db((c ** 2).sum()) - db(((y - c) ** 2).sum())
    cut = 100 * np.mean((db(py) < db(pc) - 10)[talking])
    return f'{name:30s} {amount:4.1f} | pauses {db(pn[pause].mean()):6.1f} -> {db(py[pause].mean()):6.1f} dB | worst {db(np.percentile(py[pause], 99)):6.1f} | SDR {sdr(xx):5.1f} -> {sdr(y):5.1f} | understood {stoi(c, xx):.3f} -> {stoi(c, y):.3f} | voice level {db(py[talking].mean()) - db(pc[talking].mean()):+.1f} dB, {cut:.1f}% cut'
with ThreadPoolExecutor(8) as pool:
    for line in pool.map(job, [(i, a) for i in noises.items() for a in amounts]): print(line)
