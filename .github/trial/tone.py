"""tone.py make <dir> <seconds>: a folder with a tone of our own as the game's data. tone.py check <wav>...: what was recorded."""
import array, io, math, os, sys, wave, zipfile

def make(folder, seconds):
    rate = 44100
    data = array.array("h")
    for i in range(int(rate * seconds)):
        t = i / rate
        data.append(int(12000 * math.sin(2 * math.pi * 440 * t)))
        data.append(int(12000 * math.sin(2 * math.pi * 880 * t)))
    out = io.BytesIO()
    with wave.open(out, "wb") as w:
        w.setnchannels(2); w.setsampwidth(2); w.setframerate(rate); w.writeframes(data.tobytes())
    os.makedirs(folder, exist_ok=True)
    with zipfile.ZipFile(os.path.join(folder, "All_PC_01.gro"), "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("Sounds/tone.wav", out.getvalue())

def pitch(x, rate):
    ups = [i for i in range(1, len(x)) if x[i - 1] < 0 <= x[i]]
    return (len(ups) - 1) * rate / (ups[-1] - ups[0]) if len(ups) > 2 else 0.0

def check(path):
    with wave.open(path) as w:
        rate, ch, n = w.getframerate(), w.getnchannels(), w.getnframes()
        raw = array.array("h", w.readframes(n))
    step = rate // 100  # 10 ms
    loud = []
    for at in range(0, len(raw) // ch - step, step):
        part = raw[at * ch:(at + step) * ch]
        loud.append(max(abs(v) for v in part) > 600)
    if True not in loud:
        print(f"{path}: {n / rate:.1f} s at {rate} Hz, {ch} channels: SILENT"); return
    a, z = loud.index(True), len(loud) - 1 - loud[::-1].index(True)
    gaps, run = [], 0
    for i in range(a, z + 1):
        if loud[i]:
            if run: gaps.append((i - run, run))
            run = 0
        else: run += 1
    mid = raw[(a + 30) * step * ch:(a + 130) * step * ch]
    tones = [round(pitch(mid[c::ch], rate), 1) for c in range(min(ch, 2))]
    # A jump between two samples that no tone of this loudness makes: a click.
    most = [int(2 * math.pi * f / rate * 12000 * 1.6) + 60 for f in (440, 880)]
    clicks, when = 0, {}
    for c in range(min(ch, 2)):
        x = raw[(a + 5) * step * ch + c:(z - 5) * step * ch:ch]
        for i in range(1, len(x)):
            if abs(x[i] - x[i - 1]) > most[c]:
                clicks += 1
                when[i // rate] = when.get(i // rate, 0) + 1
    print(f"{path}: sound from {a / 100:.2f} to {z / 100:.2f} s of {n / rate:.1f}, {rate} Hz, {ch} channels, pitches {tones}, "
          f"loudest {max(abs(v) for v in raw)}, clicks {clicks} in second {when}, gaps (at, 10 ms steps) {gaps[:12]}")

if sys.argv[1] == "make": make(sys.argv[2], float(sys.argv[3]))
else:
    for p in sys.argv[2:]: check(p)
