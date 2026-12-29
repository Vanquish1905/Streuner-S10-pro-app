#!/usr/bin/env python3
"""Makes the ready-made sounds of the soundboard. Nothing here is a recording of someone else's work:
effects are computed, melodies are our own arrangements of pieces whose composers died more than 70 years ago,
played with the FluidR3 instruments (MIT licence), and the voice is eSpeak NG.

Needs: numpy, scipy, ffmpeg, fluidsynth, fluid-soundfont-gm, espeak-ng.  Usage: make.py <empty folder for work files>"""
import json, os, struct, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
import numpy as np
from scipy.io import wavfile
from scipy.signal import butter, sosfilt

R = 44100
HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, '../../src-tauri/assets/sounds')
LIST = os.path.join(HERE, '../../shared/sounds.json')
SF2 = '/usr/share/sounds/sf2/FluidR3_GM.sf2'
WORK = sys.argv[1]
rng = np.random.default_rng(10)
ALL = []


def sound(id, name, group, icon):
    def add(f):
        ALL.append((id, name, group, icon, f))
        return f
    return add


# ---------------------------------------------------------------- building blocks

def T(s): return np.arange(int(s * R)) / R
def noise(s): return rng.uniform(-1, 1, int(s * R))
def filt(x, kind, f, order=2): return sosfilt(butter(order, f, kind, fs=R, output='sos'), x)
def env(n, a, d):  # rises in a seconds, then falls with time constant d
    t = np.arange(n) / R
    return np.minimum(t / max(a, 1e-4), 1) * np.exp(-np.maximum(t - a, 0) / d)
def phase(f): return 2 * np.pi * np.cumsum(f) / R
def square(p): return np.sign(np.sin(p))
def saw(p): return 2 * ((p / (2 * np.pi)) % 1) - 1
def curve(s, pts):  # [(time, value)], straight lines in between
    return np.interp(T(s), *zip(*pts))
def mix(s, *parts):  # parts: (start, signal)
    out = np.zeros(int(s * R))
    for at, x in parts:
        a = int(at * R)
        n = min(len(x), len(out) - a)
        if n > 0: out[a:a + n] += x[:n]
    return out
def room(x, secs=0.8, wet=0.25):
    tail = noise(secs) * np.exp(-T(secs) * 5 / secs)
    tail = filt(tail, 'low', 5000)
    n = len(x) + len(tail)
    y = np.fft.irfft(np.fft.rfft(x, n) * np.fft.rfft(tail, n), n)
    dry = np.pad(x, (0, len(tail)))
    return dry + y / (np.abs(y).max() + 1e-9) * np.abs(x).max() * wet
def tone(f, s, d=0.3, parts=(1,)): 
    t = T(s)
    return sum(a * np.sin(2 * np.pi * f * (k + 1) * t) for k, a in enumerate(parts)) * env(len(t), 0.003, d)


# ---------------------------------------------------------------- instruments

def midi(id, notes, programs, secs, volume=1.0):
    """notes: (start in s, length in s, pitch or pitches, loudness, channel)"""
    ev = []
    for c, p in programs.items(): ev.append((0, 0, bytes([0xC0 | c, p])))
    for at, long, ps, vel, c in notes:
        for p in (ps if isinstance(ps, (list, tuple)) else [ps]):
            ev.append((round(at * 1000), 2, bytes([0x90 | c, p, vel])))
            ev.append((round((at + long) * 1000), 1, bytes([0x80 | c, p, 0])))
    ev.sort(key=lambda e: e[:2])
    data, now = b'\x00\xff\x51\x03' + (500000).to_bytes(3, 'big'), 0
    def num(n):
        o = [n & 127]
        while n := n >> 7: o.insert(0, n & 127 | 128)
        return bytes(o)
    for at, _, b in ev:
        data += num(at - now) + b
        now = at
    data += b'\x00\xff\x2f\x00'
    f = os.path.join(WORK, id)
    with open(f + '.mid', 'wb') as o:
        o.write(b'MThd' + struct.pack('>IHHH', 6, 0, 1, 500) + b'MTrk' + struct.pack('>I', len(data)) + data)
    subprocess.run(['fluidsynth', '-ni', '-g', '0.7', '-r', str(R), '-F', f + '.wav', SF2, f + '.mid'], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    x = wavfile.read(f + '.wav')[1].astype(float).mean(axis=1) / 32768
    x = x[:int(secs * R)]
    fade = min(len(x), int(0.25 * R))
    x[-fade:] *= np.linspace(1, 0, fade)
    return x * volume

NAMES = dict(zip('C C# D D# E F F# G G# A A# B'.split(), range(12))) | {'Db': 1, 'Eb': 3, 'Gb': 6, 'Ab': 8, 'Bb': 10}
def n(s): return 12 * (int(s[-1]) + 1) + NAMES[s[:-1]]
def tune(text, beat, ch=0, vel=100, at=0.0, add=(), hold=0.92):
    """'C4:1 -:0.5 E4+G4:2': notes with their length in beats. `add` doubles them, e.g. an octave (12) lower."""
    out = []
    for w in text.split():
        p, _, l = w.partition(':')
        l = float(l or 1) * beat
        if p != '-':
            ps = [n(q) for q in p.split('+')]
            out.append((at, l * hold, sorted({q + a for q in ps for a in (0, *add)}), vel, ch))
        at += l
    return out
D = 9  # the drum channel


# ---------------------------------------------------------------- memes

@sound('airhorn', 'Air horn', 'Memes', 'megaphone')
def _():
    def blow(s):
        f = curve(s, [(0, 0.93), (0.03, 1), (s - 0.06, 1), (s, 0.9)])
        x = sum(saw(phase(f * b * k)) for b in (466, 587, 698) for k in (1, 1.006))
        x = np.tanh(filt(filt(x, 'high', 350), 'low', 5200) * 0.7)
        return x * np.minimum(1, np.minimum(T(s) / 0.012, (s - T(s)) / 0.04))
    return room(mix(2.0, (0, blow(0.14)), (0.19, blow(0.14)), (0.38, blow(0.14)), (0.57, blow(1.3))), 0.5, 0.2)

@sound('sadtrombone', 'Sad trombone', 'Memes', 'cloud-rain')
def _():
    x = midi('sadtrombone', tune('D4:1 C#4:1 C4:1 B3:4', 0.42, vel=112), {0: 57}, 3.4)
    # The last note wobbles.
    t = np.arange(len(x)) / R
    bend = 1 + np.where(t > 1.35, 0.018 * np.sin(2 * np.pi * 5.5 * t) - 0.02 * (t - 1.35), 0)
    return np.interp(np.minimum(np.cumsum(bend), len(x) - 1), np.arange(len(x)), x)

@sound('rimshot', 'Ba dum tss', 'Memes', 'drum')
def _(): return midi('rimshot', [(0, .1, 38, 118, D), (0.13, .1, 38, 105, D), (0.30, .2, 45, 120, D), (0.62, 1.6, 49, 118, D), (0.62, .1, 36, 120, D)], {}, 2.6)

@sound('boom', 'Dramatic boom', 'Memes', 'bomb')
def _():
    s = 3.2
    x = np.sin(phase(35 + 60 * np.exp(-T(s) * 9))) * env(int(s * R), 0.002, 0.75)
    hit = filt(noise(0.25), 'low', 900) * env(int(0.25 * R), 0.001, 0.05)
    return room(np.tanh(2.6 * mix(s, (0, x), (0, hit * 0.9))), 2.2, 0.55)

@sound('dundundun', 'Dun dun duuun', 'Memes', 'drama')
def _():
    low, ch = (-12, -24), {0: 61, 1: 48, 2: 47}
    t = 'C4+Eb4:1 -:0.4 B3+D4:1 -:0.4 F#3+A3+C4+Eb4:5'
    return midi('dundundun', tune(t, .36, 0, 122, add=low) + tune(t, .36, 1, 118, add=low) + tune('C2:1 -:0.4 B1:1 -:0.4 F#2:5', .36, 2, 125), ch, 4.6)

@sound('recordscratch', 'Record scratch', 'Memes', 'disc-3')
def _():
    s = 0.62
    v = curve(s, [(0, .2), (.05, 1), (.13, .1), (.17, 1.3), (.27, .1), (.32, .7), (.5, 1.7), (s, .3)])
    base = filt(noise(2), 'band', [500, 3800]) + 0.7 * saw(phase(np.full(2 * R, 190.0)))
    pos = np.abs(np.cumsum(np.sin(np.pi * T(s) / .16) * v)) * 1.6
    x = np.interp(pos % (len(base) - 1), np.arange(len(base)), base)
    return filt(x * v, 'band', [300, 6500]) * np.minimum(1, (s - T(s)) / .03)

@sound('crickets', 'Crickets', 'Memes', 'bug')
def _():
    s = 5.0
    out = filt(noise(s), 'band', [2500, 6000]) * 0.012
    for f, every, off, loud in ((4350, .78, .1, 1), (4020, 1.07, .45, .5), (4700, .93, .7, .25)):
        t = T(.34)
        chirp = np.sin(2 * np.pi * f * t) * np.maximum(0, np.sin(2 * np.pi * 26 * t)) ** 2 * np.sin(np.pi * t / .34)
        at = off
        while at < s - .4:
            out += mix(s, (at, chirp * loud * rng.uniform(.8, 1)))
            at += every * rng.uniform(.96, 1.05)
    return out

def fart(s, pts, rough):
    f = curve(s, pts) * (1 + rough * filt(noise(s), 'low', 22) * 9)
    p = phase(np.maximum(f, 20))
    x = np.maximum(0, np.sin(p)) ** 7 * (1 + .5 * filt(noise(s), 'low', 400))
    x = filt(x, 'band', [90, 900]) + .5 * filt(x, 'band', [900, 2400]) + .12 * filt(noise(s), 'band', [300, 1800]) * np.maximum(0, np.sin(p))
    return x * np.minimum(1, np.minimum(T(s) / .02, (s - T(s)) / .06))
@sound('fart', 'Fart', 'Memes', 'wind')
def _(): return fart(.75, [(0, 95), (.15, 125), (.5, 88), (.75, 62)], .05)
@sound('longfart', 'Very long fart', 'Memes', 'wind')
def _(): return fart(3.4, [(0, 80), (.4, 120), (1.1, 82), (1.6, 135), (2.2, 90), (2.6, 170), (3, 210), (3.4, 60)], .09)

@sound('boing', 'Boing', 'Memes', 'rabbit')
def _():
    s = 1.3
    f = 170 + 130 * np.exp(-T(s) * 2.2) * np.sin(2 * np.pi * (11 - 3 * T(s)) * T(s)) + 90 * T(s)
    p = phase(f)
    return (np.sin(p) + .5 * np.sin(2 * p) + .3 * np.sin(3.01 * p)) * env(int(s * R), .004, .4)

@sound('bonk', 'Bonk', 'Memes', 'gavel')
def _():
    s = .7
    x = np.sin(phase(330 + 420 * np.exp(-T(s) * 60))) * env(int(s * R), .001, .07) + .5 * tone(905, s, .04) + .3 * tone(1480, s, .025)
    return room(np.tanh(1.8 * x + filt(noise(s), 'low', 2500) * env(int(s * R), .0005, .012)), .35, .2)

@sound('fall', 'Cartoon fall', 'Memes', 'arrow-down')
def _():
    s = 2.0
    f = 1900 * (260 / 1900) ** (T(s) / s) * (1 + .012 * np.sin(2 * np.pi * 7 * T(s)))
    x = (np.sin(phase(f)) + .06 * filt(noise(s), 'band', [900, 5000])) * np.minimum(1, T(s) / .05)
    thud = np.sin(phase(45 + 90 * np.exp(-T(.6) * 25))) * env(int(.6 * R), .001, .12) + filt(noise(.6), 'low', 1300) * env(int(.6 * R), .001, .05)
    return room(mix(2.75, (0, x * .5), (2.05, thud * 1.4)), .4, .15)

@sound('slideup', 'Slide whistle up', 'Memes', 'arrow-up')
def _():
    s = .85
    f = 480 * (2100 / 480) ** ((T(s) / s) ** 1.3)
    return (np.sin(phase(f)) + .15 * np.sin(2 * phase(f)) + .05 * filt(noise(s), 'high', 2000)) * np.minimum(1, np.minimum(T(s) / .04, (s - T(s)) / .05))

@sound('suspense', 'Suspense', 'Memes', 'hourglass')
def _():
    b = []
    at = 0.0
    for i in range(18):
        l = max(.12, .44 - .022 * i)
        b += tune('E2:0.5 F2:0.5', l * 1.0, 0, min(120, 62 + 4 * i), at, (12,))
        at += l
    b.append((at, 1.4, [40, 46, 52, 58, 64], 125, 1)); b.append((at, .4, 36, 127, D)); b.append((at, 1.4, 49, 110, D))
    return midi('suspense', b, {0: 48, 1: 61}, at + 2.4)

@sound('sadviolin', 'Sad violin', 'Memes', 'cloud-rain')
def _():
    m = tune('E5:1.5 D5:0.5 C5:1 B4:1 A4:1.5 B4:0.5 C5:1 A4:1 G#4:1.5 A4:0.5 B4:2 A4:3', .52, 0, 104, hold=1.02)
    return midi('sadviolin', m + tune('A2+E3+C4:4 D3+A3+F4:4 E3+B3:4 A2+E3+C4:3', .52, 1, 58), {0: 40, 1: 48}, 8.6)

@sound('shave', 'Shave and a haircut', 'Memes', 'scissors')
def _(): return midi('shave', tune('C5:1 G4:0.5 G4:0.5 A4:1 G4:1 -:1 B4:1 C5:1', .27, 0, 112, add=(-12,)), {0: 3}, 2.8)

@sound('nana', 'Na na na na na', 'Memes', 'baby')
def _(): return midi('nana', tune('G4:1 G4:0.5 E4:1 A4:0.5 G4:1 E4:1.6', .36, 0, 112), {0: 78}, 2.9) + 0

# ---------------------------------------------------------------- crowd and show

@sound('applause', 'Applause', 'Show', 'party-popper')
def _():
    s = 5.0
    out = np.zeros(int(s * R))
    clap = [filt(noise(.05), 'band', [f, f * 2.6]) * env(int(.05 * R), .0008, .009) for f in (700, 850, 1000, 1200, 1450, 1700)]
    for who in range(70):
        at, every, c, loud = rng.uniform(0, .7), rng.uniform(.17, .27), clap[who % 6], rng.uniform(.25, 1)
        end = rng.uniform(3.2, 4.9)
        while at < end:
            a = int(at * R)
            m = min(len(c), len(out) - a)
            out[a:a + m] += c[:m] * loud * rng.uniform(.7, 1)
            at += every * rng.uniform(.9, 1.1)
    return room(out * np.interp(T(s), [0, .5, 3, 5], [.4, 1, 1, .2]), .9, .35)

@sound('drumroll', 'Drum roll', 'Show', 'drum')
def _():
    b = [(i * .034, .03, 38, int(42 + 60 * (i / 88) ** 1.5) + (i % 2) * 6, D) for i in range(88)]
    e = 88 * .034 + .05
    return midi('drumroll', b + [(e, .2, 36, 127, D), (e, 1.5, 49, 122, D), (e, .1, 38, 120, D)], {}, e + 1.8)

@sound('tada', 'Ta-da!', 'Show', 'sparkles')
def _():
    t = 'C4+E4+G4+C5:0.4 -:0.1 C4+E4+G4+C5+E5+G5:3'
    return midi('tada', tune(t, .36, 0, 120) + tune(t, .36, 1, 110, add=(-12,)) + [(.18, 1.2, 49, 105, D), (.18, .2, 36, 120, D)], {0: 61, 1: 48}, 2.3)

@sound('fanfare', 'Winner fanfare', 'Show', 'trophy')
def _():
    m = 'G4:0.33 G4:0.33 G4:0.34 C5:1 G4:0.5 C5:0.5 E5:3'
    c = 'C4+E4:0.33 C4+E4:0.33 C4+E4:0.34 E4+G4:1 E4:0.5 G4:0.5 C4+G4+C5:3'
    return midi('fanfare', tune(m, .42, 0, 120) + tune(c, .42, 1, 108, add=(-12,)) + tune('G2:1 C3:1 G2:1 C3:3', .42, 2, 120) + [(1.26, 1.5, 49, 110, D)], {0: 56, 1: 61, 2: 47}, 3.8)

@sound('circus', 'Circus march', 'Show', 'tent')
def _():  # Entry of the Gladiators, Julius Fucik, 1897
    m = 'C6:0.5 B5:0.5 A#5:0.25 B5:0.25 A#5:0.25 A5:0.25 G#5:0.5 G5:0.5 G#5:0.5 G5:0.5 F#5:0.25 G5:0.25 F#5:0.25 F5:0.25 E5:0.5 D#5:0.5'
    bass = ' '.join(['C3:0.5 E4+G4:0.5 G2:0.5 E4+G4:0.5'] * 4)
    return midi('circus', tune(m + ' ' + m, .5, 0, 112, add=(-12,)) + tune(bass, .5, 1, 88, add=()) + [(i * .5, .1, 36, 90, D) for i in range(8)] + [(i * .5 + .25, .1, 38, 60, D) for i in range(8)]
                + tune('C5+E5+G5+C6:0.6', .5, 0, 118, 4), {0: 72, 1: 58}, 4.9)

@sound('dramaorgan', 'Haunted organ', 'Show', 'ghost')
def _():  # Toccata in D minor, J. S. Bach
    t = 'A5:0.18 G5:0.18 A5:1.7 G5:0.16 F5:0.16 E5:0.16 D5:0.16 C#5:0.5 D5:1.9'
    return midi('dramaorgan', tune(t, 1, 0, 115, add=(-12,), hold=.99), {0: 19}, 6.2)

# ---------------------------------------------------------------- games

@sound('coin', 'Coin', 'Games', 'coins')
def _(): return mix(.75, (0, square(phase(np.full(int(.07 * R), 1108.7))) * .5), (.07, square(phase(np.full(int(.6 * R), 1661.2))) * .5 * env(int(.6 * R), .001, .16)))

def chip(notes, step, last=.3):
    out = []
    for i, m in enumerate(notes):
        l = last if i == len(notes) - 1 else step
        f = 440 * 2 ** ((m - 69) / 12)
        out.append((i * step, square(phase(np.full(int(l * R), f))) * .45 * env(int(l * R), .001, .5 * l)))
    return filt(mix(len(notes) * step + last, *out), 'low', 9000)
@sound('levelup', 'Level up', 'Games', 'arrow-up')
def _(): return chip([60, 64, 67, 72, 67, 72, 76, 79, 84], .065, .55)
@sound('powerup', 'Power up', 'Games', 'zap')
def _():
    s = .9
    f = 220 * 2 ** (np.floor(T(s) * 24) / 24 / s * 2.4 + (np.floor(T(s) * 48) % 2) * .33)
    return filt(square(phase(f)), 'low', 7000) * np.minimum(1, (s - T(s)) / .15)
@sound('jump', 'Jump', 'Games', 'rabbit')
def _(): return filt(square(phase(curve(.3, [(0, 260), (.3, 880)]))), 'low', 6000) * env(int(.3 * R), .002, .2)
@sound('laser', 'Laser', 'Games', 'zap')
def _():
    one = saw(phase(180 + 2600 * np.exp(-T(.28) * 13))) * env(int(.28 * R), .001, .12)
    return room(filt(mix(.75, (0, one), (.17, one), (.34, one)), 'low', 8000), .3, .15)
@sound('explosion', 'Explosion', 'Games', 'bomb')
def _():
    s = 3.0
    x = filt(noise(s), 'low', 1400) * env(int(s * R), .003, .32) * 2.2 + filt(noise(s), 'low', 260) * env(int(s * R), .01, .8) * 5
    x += np.sin(phase(30 + 90 * np.exp(-T(s) * 8))) * env(int(s * R), .001, .5) * 1.4
    return room(np.tanh(1.7 * x), 1.4, .3)
@sound('gameover', 'Game over (8-bit)', 'Games', 'skull')
def _(): return mix(2.6, (0, chip([67, 64, 60], .2, .2)), (.62, chip([57, 59, 57, 56, 58, 56], .1, .1)), (1.24, chip([55, 52, 48], .22, .75)))
@sound('rocket', 'Rocket launch', 'Games', 'rocket')
def _():
    s = 4.2
    x = filt(noise(s), 'low', 700) * 2 + filt(noise(s), 'band', [900, 4500]) * curve(s, [(0, 0), (1.2, .5), (3, .9), (s, .3)])
    return np.tanh(x * curve(s, [(0, .1), (.8, 1.2), (2.8, 1.6), (s, 0)])) 
@sound('sword', 'Sword', 'Games', 'sword')
def _():
    s = 1.3
    ring = sum(a * np.sin(2 * np.pi * f * T(s)) * env(int(s * R), .001, d) for f, a, d in ((2137, 1, .35), (3361, .8, .28), (4873, .6, .2), (6620, .4, .14), (1290, .4, .2)))
    return mix(1.55, (0, filt(noise(.2), 'band', [1800, 7000]) * np.sin(np.pi * T(.2) / .2) ** 2 * 1.2), (.17, ring * .6 + filt(noise(s), 'high', 3500) * env(int(s * R), .0005, .02)))

# ---------------------------------------------------------------- answers and alarms

@sound('correct', 'Correct', 'Signals', 'circle-check')
def _(): return mix(1.3, (0, tone(784, .4, .18, (1, .3, .15))), (.13, tone(1046.5, 1.1, .35, (1, .3, .15))))
@sound('wrong', 'Wrong buzzer', 'Signals', 'circle-x')
def _():
    s = .95
    return np.tanh(filt(saw(phase(np.full(int(s * R), 116.5))) + saw(phase(np.full(int(s * R), 155.6))), 'low', 2600)) * np.minimum(1, np.minimum(T(s) / .01, (s - T(s)) / .03))
@sound('ding', 'Ding', 'Signals', 'bell')
def _(): return sum(a * tone(1318.5 * r, 1.9, d) for r, a, d in ((1, 1, .5), (2.76, .5, .25), (5.4, .25, .12), (2, .2, .4)))
@sound('boxingbell', 'Boxing bell', 'Signals', 'bell')
def _():
    b = sum(a * tone(f, 1.6, d) for f, a, d in ((880, 1, .5), (1320, .6, .35), (2210, .7, .3), (3120, .4, .16), (4530, .3, .09)))
    return mix(2.2, (0, b), (.24, b), (.48, b))
@sound('cash', 'Cha-ching', 'Signals', 'coins')
def _():
    bell = sum(a * tone(f, 1.2, d) for f, a, d in ((2093, 1, .3), (4210, .5, .2), (5587, .3, .12)))
    clack = filt(noise(.06), 'band', [900, 5000]) * env(int(.06 * R), .001, .014)
    coins = [(.42 + .045 * i + rng.uniform(0, .02), tone(rng.uniform(4200, 7600), .15, .03) * .3) for i in range(12)]
    return mix(1.6, (0, clack * 2), (.09, clack * 1.4), (.17, bell), *coins)
@sound('doorbell', 'Doorbell', 'Signals', 'door-open')
def _(): return midi('doorbell', tune('E5:1 C5:2.6', .55, 0, 120, hold=1), {0: 14}, 2.8)
@sound('knock', 'Knock knock', 'Signals', 'door-open')
def _():
    k = np.sin(phase(105 + 120 * np.exp(-T(.16) * 70))) * env(int(.16 * R), .001, .03) + filt(noise(.16), 'band', [300, 1500]) * env(int(.16 * R), .0005, .012)
    return room(mix(1.5, (0, k), (.19, k * .8), (.38, k), (.85, k), (1.04, k * .9)), .3, .25)
@sound('alarm', 'Red alert', 'Signals', 'siren')
def _():
    one = np.tanh(2 * filt(saw(phase(curve(.75, [(0, 430), (.55, 860), (.75, 860)]))), 'low', 3000)) * np.minimum(1, (.75 - T(.75)) / .05)
    return room(mix(2.7, (0, one), (.9, one), (1.8, one)), .5, .2)
@sound('siren', 'Siren', 'Signals', 'siren')
def _():
    s = 3.6
    p = phase(np.where((T(s) / .6).astype(int) % 2 == 0, 440.0, 585.0))
    return filt(square(p) + .6 * np.sin(p), 'low', 2300) * np.minimum(1, np.minimum(T(s) / .05, (s - T(s)) / .2))
@sound('countdown', 'Countdown', 'Signals', 'timer')
def _():
    b, e = (np.sin(2 * np.pi * f * T(l)) * np.minimum(1, (l - T(l)) / .02) for f, l in ((880, .14), (1760, .6)))
    return mix(3.7, (0, b), (1, b), (2, b), (3, e))
@sound('phone', 'Old phone', 'Signals', 'phone')
def _():
    r = sum(a * np.sin(2 * np.pi * f * T(1.1)) for f, a in ((1420, 1), (1780, .8), (2960, .5), (4100, .25))) * (.35 + .65 * np.maximum(0, np.sin(2 * np.pi * 21 * T(1.1))) ** .6)
    r *= np.minimum(1, (1.1 - T(1.1)) / .15)
    return mix(3.0, (0, r), (1.7, r))
@sound('clock', 'Ticking clock', 'Signals', 'alarm-clock')
def _():
    tick = lambda f: filt(noise(.05), 'band', [f, f * 2]) * env(int(.05 * R), .0005, .006) + .6 * tone(f * 1.3, .05, .007)
    return room(mix(5.0, *[(i * .5, tick(2600 if i % 2 else 1900)) for i in range(10)]), .15, .12)

# ---------------------------------------------------------------- classics

@sound('beethoven', "Beethoven's Fifth", 'Classics', 'eighth-notes')
def _():
    t = '-:0.5 G4:0.5 G4:0.5 G4:0.5 Eb4:3.2 -:0.3 F4:0.5 F4:0.5 F4:0.5 D4:4.5'
    return midi('beethoven', tune(t, .31, 0, 122, add=(-12, -24)) + tune(t, .31, 1, 100, add=(-12,)), {0: 48, 1: 71}, 4.3)
@sound('valkyries', 'Ride of the Valkyries', 'Classics', 'eighth-notes')
def _():  # Richard Wagner, 1856
    t = 'B3:0.75 F#3:0.25 B3:0.5 D4:1.5 B3:1.5 D4:0.75 B3:0.25 D4:0.5 F#4:1.5 D4:1.5 F#4:0.75 D4:0.25 F#4:0.5 A4:1.5 A3:1.5 D4:0.75 A3:0.25 D4:0.5 F#4:3.4'
    c = 'B2+D3+F#3:4.5 B2+D3+F#3:4.5 D3+F#3+A3:4.5 D3+F#3+A3:4.9'
    return midi('valkyries', tune(t, .4, 0, 120, add=(12,)) + tune(c, .4, 1, 86, hold=1), {0: 61, 1: 48}, 7.9)
@sound('mountainking', 'Hall of the Mountain King', 'Classics', 'mountain')
def _():  # Edvard Grieg, 1875
    a = 'B2:0.5 C#3:0.5 D3:0.5 E3:0.5 F#3:0.5 D3:0.5 F#3:1 '
    m = a + 'F3:0.5 C#3:0.5 F3:1 E3:0.5 C3:0.5 E3:1 ' + a[:-6] + 'F#3:0.5 B3:0.5 A3:0.5 F#3:0.5 D3:0.5 F#3:0.5 A3:2'
    b = ' '.join(['B1:1 F#2:1'] * 8)
    return midi('mountainking', tune(m, .4, 0, 112, hold=.6) + tune(m, .4, 1, 104, add=(12,), hold=.6) + tune(b, .4, 1, 80, hold=.6), {0: 70, 1: 45}, 7.2)
@sound('cancan', 'Can-can', 'Classics', 'party-popper')
def _():  # Jacques Offenbach, 1858
    m = 'D5:2 E5:0.5 G5:0.5 F#5:0.5 E5:0.5 A5:1 A5:1 A5:0.5 B5:0.5 F#5:0.5 G5:0.5 E5:1 E5:1 E5:0.5 G5:0.5 F#5:0.5 E5:0.5 D5:0.5 D6:0.5 C#6:0.5 B5:0.5 A5:0.5 G5:0.5 F#5:0.5 E5:0.5 D5:1'
    b = 'D3:0.5 F#4+A4:0.5 ' * 4 + 'D3:0.5 F#4+A4:0.5 ' * 2 + 'A2:0.5 G4+C#5:0.5 ' * 4 + 'D3:0.5 F#4+A4:0.5 ' * 2 + 'A2:0.5 G4+C#5:0.5 ' * 2 + 'D3+F#4+A4:1'
    return midi('cancan', tune(m, .36, 0, 118) + tune(m, .36, 1, 100, add=(12,)) + tune(b, .36, 2, 84, hold=.6) + [(i * .36, .1, 36 if i % 2 == 0 else 38, 78, D) for i in range(15)], {0: 48, 1: 72, 2: 45}, 6.0)
@sound('williamtell', 'William Tell gallop', 'Classics', 'eighth-notes')
def _():  # Gioachino Rossini, 1829
    g = 'G4:0.25 G4:0.25 G4:0.5 '
    a = g * 2 + 'G4:0.25 G4:0.25 C5:0.5 D5:0.5 E5:0.5 '
    m = a + g * 2 + 'G4:0.25 G4:0.25 E5:0.5 D5:0.5 B4:0.5 ' + a + 'C5:0.25 E5:0.25 G5:1 F5:0.25 E5:0.25 D5:0.25 -:0.25 C5:0.5 E5:0.5 C5:0.9'
    return midi('williamtell', tune(m, .42, 0, 118, hold=.7) + tune(m, .42, 1, 96, add=(-12,), hold=.7), {0: 56, 1: 48}, 7.3)
@sound('bridal', 'Here comes the bride', 'Classics', 'heart')
def _():  # Richard Wagner, 1850
    m = 'C4:1 F4:0.75 F4:0.25 F4:2 C4:1 G4:0.75 E4:0.25 F4:2.4'
    return midi('bridal', tune(m, .58, 0, 112, add=(12,)) + tune('-:1 F3+A3+C4:3 -:1 C3+G3+Bb3:1 F3+A3+C4:2.4', .58, 0, 90), {0: 19}, 5.8)
@sound('hallelujah', 'Hallelujah', 'Classics', 'church')
def _():  # G. F. Handel, 1741
    one, two = 'D5+A4+F#4:1.5 A4+F#4+D4:0.5 B4+G4+D4:0.5 A4+F#4+D4:0.5 -:1 ', 'D5+A4+F#4:0.25 D5+A4+F#4:0.25 D5+A4+F#4:0.5 -:0.5 '
    m = one * 2 + two * 2 + 'D5+A4+F#4:0.25 D5+A4+F#4:0.25 C#5+A4+E4:0.5 D5+A4+F#4:1.8'
    return midi('hallelujah', tune(m, .5, 0, 122, hold=.97) + tune(m, .5, 1, 88, add=(-12,)), {0: 52, 1: 61}, 7.6)
@sound('sunrise', 'Epic sunrise', 'Classics', 'sun')
def _():  # Also sprach Zarathustra, Richard Strauss, 1896
    m = 'C4:2 G4:2 C5:3.6 E4+G4+C5+E5:0.4 Eb4+G4+C5+Eb5:4'
    drums = [(4.6 + i * .27, .2, 48 if i % 2 == 0 else 43, 120, 2) for i in range(9)]
    return midi('sunrise', tune(m, .58, 0, 120, hold=1) + tune('C2+G2+C3:7.6 C3+G3:0.4 C3+G3+Eb4:4', .58, 1, 96, hold=1) + drums, {0: 56, 1: 19, 2: 47}, 8.0)
@sound('funeral', 'Funeral march', 'Classics', 'skull')
def _():  # Frédéric Chopin, 1839
    m = 'Bb3:1 Bb3:0.75 Bb3:0.25 Bb3:1 Db4:0.75 C4:0.25 C4:0.75 Bb3:0.25 Bb3:0.75 A3:0.25 Bb3:1.6'
    b = 'Bb1+F2+Bb2:1 Bb1+Gb2+Bb2:1 ' * 3 + 'Bb1+F2+Bb2:1.6'
    return midi('funeral', tune(m, .72, 0, 112, add=(-12,)) + tune(b, .72, 1, 98) + tune('Bb1:1 ' * 6 + 'Bb1:1.6', .72, 2, 90), {0: 61, 1: 0, 2: 47}, 6.4)
@sound('doomchoir', 'Doom choir', 'Classics', 'flame')
def _():  # Dies irae, a chant from the 13th century
    m = 'F4:1 E4:1 F4:1 D4:1 E4:1 C4:1 D4:1 D4:2'
    return midi('doomchoir', tune(m, .5, 0, 122, add=(-12, -24), hold=1) + tune('D2:4 A1:2 D2:3', .5, 1, 110, hold=1) + [(0, 3, 38, 110, 2), (3, 2, 38, 110, 2)], {0: 52, 1: 48, 2: 14}, 5.6)
@sound('odetojoy', 'Ode to Joy', 'Classics', 'eighth-notes')
def _():  # Ludwig van Beethoven, 1824
    m = 'E4:1 E4:1 F4:1 G4:1 G4:1 F4:1 E4:1 D4:1 C4:1 C4:1 D4:1 E4:1 E4:1.5 D4:0.5 D4:2'
    return midi('odetojoy', tune(m, .4, 0, 112, add=(12,)) + tune('C3+G3:4 G2+D3+B3:4 C3+G3:4 G2+D3+B3:4', .4, 1, 86), {0: 61, 1: 48}, 7.0)

# ---------------------------------------------------------------- around us

@sound('thunder', 'Thunder', 'Atmosphere', 'cloud-lightning')
def _():
    s = 5.0
    rumble = filt(noise(s), 'low', 130, 3) * 9 * np.interp(T(s), [0, .15, .6, 1.2, 1.7, 2.6, 5], [.2, 1, .5, .9, .4, .5, 0]) * (1 + filt(noise(s), 'low', 6) * 12)
    crack = filt(noise(.7), 'band', [400, 5000]) * env(int(.7 * R), .002, .09) * (1 + .8 * np.sign(filt(noise(.7), 'low', 60)))
    return room(np.tanh(mix(s, (0, rumble), (.05, crack * 1.2))), 2, .35)
@sound('heartbeat', 'Heartbeat', 'Atmosphere', 'heart-pulse')
def _():
    b = lambda f: np.sin(phase(f + 35 * np.exp(-T(.22) * 30))) * env(int(.22 * R), .006, .055)
    return np.tanh(2.2 * mix(4.0, *[(i * .9 + d, b(f) * a) for i in range(4) for d, f, a in ((0, 52, 1), (.27, 62, .75))]))
@sound('horrorwind', 'Creepy wind', 'Atmosphere', 'wind')
def _():
    s, k = 6.0, int(.02 * R)
    x, out = noise(s), np.zeros(int(s * R))
    for f, r, o in ((420, .37, 0), (640, .23, 2), (980, .31, 4)):
        slow = .5 + .5 * np.sin(2 * np.pi * r * T(s) + o)
        out += filt(x, 'band', [f * .94, f * 1.06]) * (.15 + slow ** 2)
    return out * np.minimum(1, np.minimum(T(s) / .8, (s - T(s)) / 1))
@sound('jumpscare', 'Jump scare', 'Atmosphere', 'ghost')
def _():
    s = 1.9
    x = sum(saw(phase(f * curve(s, [(0, .8), (.06, 1), (s, 1.05)]) * (1 + .012 * np.sin(2 * np.pi * (6 + i) * T(s))))) for i, f in enumerate((740, 787, 1110, 1190, 1567, 1660, 98)))
    return room(np.tanh(.8 * filt(x, 'high', 120)) * env(int(s * R), .008, .7), 1, .3)
@sound('magic', 'Magic', 'Atmosphere', 'wand-sparkles')
def _():
    x = [(i * .045, tone(1046.5 * 2 ** (m / 12), .9, .28, (1, .25))) for i, m in enumerate([0, 2, 4, 7, 9, 12, 14, 16, 19, 21, 24, 26, 28, 31, 33, 36])]
    return room(mix(1.8, *x), 1, .4)
@sound('whoosh', 'Whoosh', 'Atmosphere', 'fan')
def _():
    s, out = .7, np.zeros(int(.7 * R))
    x = noise(s)
    for i in range(12):  # a band that moves up and down again
        c = i / 11
        out += filt(x, 'band', [300 * 9 ** c, 520 * 9 ** c]) * np.exp(-((np.sin(np.pi * T(s) / s) - c) / .13) ** 2)
    return out * np.sin(np.pi * T(s) / s) ** 1.5
@sound('typing', 'Fast typing', 'Atmosphere', 'keyboard')
def _():
    at, p = 0.05, []
    while at < 2.8:
        f = rng.uniform(1300, 2300)
        p.append((at, (filt(noise(.04), 'band', [f, f * 2.4]) * env(int(.04 * R), .0005, .006) + .3 * tone(f / 6, .04, .01)) * rng.uniform(.6, 1)))
        at += rng.choice([.06, .08, .1, .13, .2])
    return mix(3.0, *p)

# ---------------------------------------------------------------- robot voice

def say(id, text, pitch=30, speed=135):
    f = os.path.join(WORK, id + '.wav')
    subprocess.run(['espeak-ng', '-v', 'en-us', '-p', str(pitch), '-s', str(speed), '-a', '160', '-w', f, text], check=True)
    r, x = wavfile.read(f)
    x = x.astype(float) / 32768
    x = np.interp(np.arange(0, len(x), r / R), np.arange(len(x)), x)
    # A second voice a little lower makes it a robot.
    ring = x * np.sin(2 * np.pi * 55 * np.arange(len(x)) / R)
    return room(np.tanh(2 * (x + .5 * ring)), .25, .12)
for id, name, text, p, v, ic in (
    ('v-bruh', 'Bruh', 'bruuh.', 5, 95, 'bot'), ('v-nope', 'Nope', 'Nope!', 25, 120, 'x'), ('v-letsgo', "Let's go!", "Let's gooo!", 55, 130, 'rocket'),
    ('v-skill', 'Skill issue', 'Skill issue.', 20, 125, 'bot'), ('v-gg', 'Good game', 'Good game, everyone!', 35, 135, 'gamepad-2'),
    ('v-why', 'Why are you like this?', 'Why. are you. like this?', 25, 130, 'bot'), ('v-lag', "It's the lag", "It was not me. It was the lag.", 30, 140, 'wifi'),
    ('v-self', 'Self-destruct', 'Warning. Self destruct in 3. 2. 1.', 15, 130, 'siren'), ('v-mute', "You're muted", 'You are muted.', 35, 130, 'mic-off'),
    ('v-snack', 'Snack break', 'Attention. It is time for a snack.', 30, 135, 'megaphone')):
    ALL.append((id, name, 'Robot voice', ic, lambda id=id, t=text, p=p, v=v: say(id, t, p, v)))


# ---------------------------------------------------------------- finishing

def finish(x):
    """Without silence around it, and all about equally loud."""
    x = np.asarray(x, float)
    x = filt(x - x.mean(), 'high', 25)
    loud = np.flatnonzero(np.abs(x) > np.abs(x).max() * .004)
    x = x[max(0, loud[0] - 50):loud[-1] + 1]
    f = min(len(x), int(.02 * R))
    x[-f:] *= np.linspace(1, 0, f)
    w = int(.05 * R)
    parts = np.sqrt(np.convolve(x ** 2, np.ones(w) / w, 'same')[::w // 2])
    level = np.sqrt(np.mean(np.sort(parts)[len(parts) // 2:] ** 2))  # the louder half
    x = x * min(.17 / level, 2.5 / np.abs(x).max())
    a = np.abs(x)  # round off the peaks
    return np.where(a > .6, np.sign(x) * (.6 + .32 * np.tanh((a - .6) / .32)), x)

only = sys.argv[2:]
made = [(i, n_, g, ic, finish(f())) for i, n_, g, ic, f in ALL if not only or i in only]
def save(m):
    raw = os.path.join(WORK, m[0] + '.out.wav')
    wavfile.write(raw, R, (m[4] * 32767).astype(np.int16))
    subprocess.run(['ffmpeg', '-v', 'error', '-y', '-i', raw, '-map_metadata', '-1', '-fflags', '+bitexact', '-flags:a', '+bitexact', '-c:a', 'libvorbis', '-q:a', '2', os.path.join(OUT, m[0] + '.ogg')], check=True)
with ThreadPoolExecutor(8) as p: list(p.map(save, made))
if not only:
    rows = [json.dumps({'id': i, 'name': n_, 'group': g, 'icon': ic, 'secs': round(len(x) / R, 1)}, ensure_ascii=False) for i, n_, g, ic, x in made]
    open(LIST, 'w').write('[\n  ' + ',\n  '.join(rows) + '\n]\n')
for i, n_, g, ic, x in made: print(f'{i:14} {len(x) / R:5.2f}s peak {np.abs(x).max():.2f} rms {np.sqrt(np.mean(x ** 2)):.3f}')
