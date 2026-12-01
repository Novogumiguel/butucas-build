"""One report of a capture.sh run: fps, where the frame's time goes on the
layer's threads, the card's time per command, the PC's counters and the CPU
profile, in report.md beside the files."""
import csv, datetime, glob, os, re, statistics, subprocess, sys

D = sys.argv[1]
NORMAL = (140, 182)   # seconds after the start: plain play (old runs)
TIMED = (190, 245)    # the card timed per command (old runs)
ansi = re.compile(r'\x1b\[[0-9;]*m')
lines = []
for raw in open(os.path.join(D, 'game.log'), encoding='utf-8', errors='replace'):
    s = ansi.sub('', raw.rstrip('\n'))
    m = re.match(r'(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z\s+(\w+)\s+(\S+): (.*)', s)
    if m:
        t = datetime.datetime.fromisoformat(m.group(1) + '+00:00').timestamp()
        lines.append((t, m.group(2), m.group(3), m.group(4)))
    elif lines:
        lines.append((lines[-1][0], '', '', s))
start = lines[0][0] if lines else 0
# capture.sh writes the measured window (seconds since 1970) once the world
# held still; the card's times are read in the same one.
try:
    a, b = (int(x) for x in open(os.path.join(D, 'window')).read().split())
    NORMAL = TIMED = (a - start, b - start)
except (OSError, ValueError):
    pass
def window(w):
    return [l for l in lines if w[0] <= l[0] - start < w[1]]
def last(w, needle):
    hit = [l[3] for l in window(w) if needle in l[3]]
    return hit[-1] if hit else '(none)'
out = []
p = out.append
p('# Capture %s\n' % os.path.basename(D))
crash = [l[3] for l in lines if re.search(r'unhandled exception|DEVICE_REMOVED|device removed|panicked', l[3])]
p('**Crash/device loss:** %s\n' % (crash[0][:200] if crash else 'none'))
fps = [float(x) for l in window(NORMAL) for x in re.findall(r'([\d.]+) fps, [\d.]+ ms/frame', l[3])]
if fps:
    p('## Frame rate (%d-%d s after the log began, the world held still)\nmedian **%.1f fps** (%.0f ms), min %.1f, max %.1f, %d samples\n' % (
        NORMAL[0], NORMAL[1], statistics.median(fps), 1000 / statistics.median(fps), min(fps), max(fps), len(fps)))
else:
    p('## Frame rate\nno samples in the window (not in the world?)\n')
intervals = [float(x) for l in window(NORMAL) if l[3].startswith('frame times, ms: ') for x in l[3][17:].split()]
ft = sorted(intervals)
def pct(samples, q):
    return samples[min(len(samples) - 1, int(q * len(samples)))]
summary = 'no frame times'
if ft:
    summary = 'frame p50 %.1f ms (%.1f fps), p95 %.1f ms, p99 %.1f ms, max %.1f ms over %d frames' % (
        pct(ft, .5), 1000 / pct(ft, .5), pct(ft, .95), pct(ft, .99), ft[-1], len(ft))
    p('frame times (%d-%d s): %s\n' % (NORMAL[0], NORMAL[1], summary))
if len(intervals) > 1:
    changes = sorted(abs(after - before) for before, after in zip(intervals, intervals[1:]))
    p('change between consecutive frame intervals: p50 %.1f ms, p95 %.1f ms over %d pairs\n' % (
        pct(changes, .5), pct(changes, .95), len(changes)))
# Freezes: only the "freeze over" lines count (the watchdog also writes a
# "frozen" line per freeze, so counting both doubles it). Phase by the freeze's
# start: boot before 10 s, load until the first fps line with 1000 or more
# draws a frame, world after that.
world_at = None
for l in lines:
    m = re.search(r'[\d.]+ fps, [\d.]+ ms/frame.*?(\d+) draws/frame', l[3])
    if m and int(m.group(1)) >= 1000:
        world_at = l[0] - start
        break
frz = []
for l in lines:
    m = re.match(r'freeze over: the frame took (\d+) ms; seen every \d+ ms in: (.*)', l[3])
    if not m:
        continue
    dur = int(m.group(1))
    t0 = l[0] - start - dur / 1000
    ph = 'boot' if t0 < 10 else 'load' if world_at is None or t0 < world_at else 'world'
    body = re.split(r'; \d+ hard page faults|; thread \d+(?: \([^)]*\))? [\d]+ ms of CPU', m.group(2))[0]
    named = {}
    for n, ms in re.findall(r"(?:(?<=: )|(?<=, ))'((?:[^']|'(?=\w))+)' (\d+) ms", body):
        named[n] = max(named.get(n, 0), int(ms))
    frz.append((t0, dur, ph, sorted(named.items(), key=lambda x: -x[1])[:3]))
counts = dict((k, sum(1 for f in frz if f[2] == k)) for k in ('boot', 'load', 'world'))
p('## Freezes (%d "freeze over" lines: boot %d, load %d, world %d)' % (len(frz), counts['boot'], counts['load'], counts['world']))
p('world starts at %s s (first fps line with 1000 or more draws/frame)\n' % ('%.0f' % world_at if world_at is not None else 'never'))
for t0, dur, ph, top in frz:
    p('- %s at %.0f s, %d ms: %s' % (ph, t0, dur, '; '.join("'%s' %d ms" % x for x in top) or '(no named phase)'))
wft = [float(x) for l in lines if world_at is not None and l[0] - start >= world_at and l[3].startswith('frame times, ms: ') for x in l[3][17:].split()]
if wft:
    p('\nframes from world start to the end of the log: %d over 100 ms, %d over 250 ms, of %d' % (
        sum(1 for x in wft if x > 100), sum(1 for x in wft if x > 250), len(wft)))
draws = [int(x) for l in window(NORMAL) for x in re.findall(r'(\d+) draws/frame', l[3])]
if not draws and world_at is not None:
    draws = [int(x) for l in lines if l[0] - start >= world_at for x in re.findall(r'(\d+) draws/frame', l[3])]
med_draws = statistics.median(draws) if draws else None
scene = ''
if med_draws is not None:
    p('median draws/frame in the window: %.0f' % med_draws)
    try:
        base = float(os.environ['BASE_DRAWS'])
        if abs(med_draws - base) > 0.10 * base:
            scene = ' OTHER SCENE (draws %.0f vs base %.0f, >10%% off)' % (med_draws, base)
            p('**other scene: %.0f draws against the base %.0f, more than 10 %% off; do not compare the times**' % (med_draws, base))
    except (KeyError, ValueError):
        pass
p('')
p('## Where the frame goes (layer threads, per frame)')
for needle in ['preparing per frame, the submitting thread', 'of the waiting for the card in settles',
               'waited for flights, per frame', 'the relay per frame', 'submissions prepared by a thread of ours',
               'shader writes looked for on the CPU', 'steps done on the card instead']:
    p('- ' + last(NORMAL, needle)[:900])
p('\n## Memory')
for needle in ['the card: ', 'memory: ', 'memory in blocks', "host copies in the card's memory", 'the copies made hold']:
    p('- ' + last(NORMAL, needle)[:600])
p('\n## The card\'s time per command (timed, %d-%d s)' % TIMED)
by = [l[3] for l in window(TIMED) if "the card's time by" in l[3]]
# the last full block
blocks, cur = [], []
for l in by:
    if 'all ' in l and 'kinds together' in l and cur:
        blocks.append(cur); cur = []
    cur.append(l)
if cur: blocks.append(cur)
for l in (blocks[-1] if blocks else ['(none: no timing line in the window; diagnostics builds time the card with TIMING=lists, lite or 1, release builds have no timing)']):
    p('- ' + l.strip()[:700])
slow = {}
for l in window(TIMED):
    m = re.search(r'slow list command, ([\d.]+) ms: (.*)', l[3])
    if m:
        k = re.sub(r'0x[0-9a-f]+', '#', m.group(2))[:160]
        n, ms = slow.get(k, (0, 0.0)); slow[k] = (n + 1, ms + float(m.group(1)))
if slow:
    p('\nslowest commands of lists over 50 ms (count, total ms):')
    for k, (n, ms) in sorted(slow.items(), key=lambda x: -x[1][1])[:15]:
        p('- %4d  %8.1f ms  %s' % (n, ms, k))
tl = sorted(glob.glob(os.path.join(D, 'timeline*.txt')))
p('\n## Timeline (3 frames): %s' % (os.path.basename(tl[0]) if tl else 'none written'))
if tl:
    p('```'); p(''.join(open(tl[0], encoding='utf-8', errors='replace').readlines()[:120])); p('```')
p('\n## GPU (nvidia-smi dmon)')
try:
    rows = [r.split() for r in open(os.path.join(D, 'gpu.txt')) if r.strip() and not r.startswith('#')]
    hdr = [h for h in open(os.path.join(D, 'gpu.txt')).readline().lstrip('#').split()]
    cols = list(zip(*rows))
    p(' | '.join('%s %s' % (h, round(statistics.mean(float(x) for x in c if x not in '-'), 1)) for h, c in zip(hdr, cols) if all(x != '-' for x in c) and h != 'gpu'))
except Exception as e:
    p('(no data: %s)' % e)
p('\n## PC (typeperf, averages)')
try:
    rows = [r for r in csv.reader(open(os.path.join(D, 'paging.csv'), encoding='utf-8', errors='replace')) if len(r) > 3]
    for i, h in enumerate(rows[0][1:], 1):
        v = [float(r[i]) for r in rows[1:] if r[i].strip()]
        if v:
            name = h.split(chr(92))[-1]; obj = h.split(chr(92))[-2]
            val = statistics.mean(v)
            p('- %s %s: %s' % (obj, name, ('%.0f MB' % val) if 'MBytes' in name else ('%.0f MB' % (val / 2**20)) if 'Bytes' in name or 'Working' in name else '%.1f' % val))
except Exception as e:
    p('(no data: %s)' % e)
p('\n## CPU profile (15 s)')
etl = os.path.join(D, 'cpu.etl')
if os.path.exists(etl):
    samply = os.path.expanduser(r'~\.cache\samply\bin\samply.exe')
    js = os.path.join(D, 'cpu.json.gz')
    subprocess.run([samply, 'import', etl, '-s', '--unstable-presymbolicate', '-o', js], capture_output=True)
    r = subprocess.run([sys.executable, '-I', os.path.join(os.path.dirname(__file__), 'prof.py'), js, 'victory',
                        os.path.join(D, 'victory.exe')],
                       capture_output=True, text=True)
    p('```'); p('\n'.join(r.stdout.splitlines()[:60])); p('```')
else:
    p('no trace (the admin prompt was not accepted?)')
text = '\n'.join(out)
open(os.path.join(D, 'report.md'), 'w', encoding='utf-8').write(text)
gpu = re.search(r'all \d+ kinds together: ([\d.]+) ms a frame', text)
# One line to stdout: the result of the run at a glance.
mem = ''
try:
    v = dict(zip(*[iter(open(os.path.join(D, 'mem.txt'), encoding='utf-8', errors='replace').read().split())] * 2))
    gb = lambda k: float(v[k].replace(',', '.')) / 2**30
    mem = '; RAM %.1f GB in use (%s private), %.1f GB committed; VRAM %.1f GB (+%.1f GB of PC memory mapped)' % (gb('ws'), ('%.1f GB' % gb('private')) if 'private' in v else '?', gb('commit'), gb('vram'), gb('shared'))
except Exception:
    pass
print('%s: %s%s; card %s ms/frame; freezes %d (boot %d, load %d, world %d)%s; crash: %s' % (os.path.basename(D), summary, mem,
      gpu.group(1) if gpu else '?', len(frz), counts['boot'], counts['load'], counts['world'], scene, crash[0][:80] if crash else 'none'))
