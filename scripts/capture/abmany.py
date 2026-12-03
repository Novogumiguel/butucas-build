"""Many switches from one run: `VICTORY_AB=<seconds>r,<switch>..` (crates/victory-gpu/src/ab.rs).

Each phase's median is fitted as a level that drifts slowly plus one effect per
switch (least squares; phases are weighted by their frames, and the two phases
of a pair share their level, so the drift of the scene drops out).
Usage: python -I abmany.py <capture directory or game.log> [--what p50|mean|p95|list|submit|wide|ours|rest|cpu]
(list and after: the CPU that group of threads took, ms a frame; cpu: all of them.) One line per switch: effect on the frame in ms (negative is faster), its
standard error, and effect / error (2 and more is a finding).
"""
import math
import os
import re
import sys


def solve(a, b):
    n = len(b)
    m = [row[:] + [b[i]] + [1.0 if i == j else 0.0 for j in range(n)] for i, row in enumerate(a)]
    for c in range(n):
        p = max(range(c, n), key=lambda r: abs(m[r][c]))
        m[c], m[p] = m[p], m[c]
        if abs(m[c][c]) < 1e-12:
            return None
        d = m[c][c]
        m[c] = [x / d for x in m[c]]
        for r in range(n):
            if r != c and m[r][c]:
                f = m[r][c]
                m[r] = [x - f * y for x, y in zip(m[r], m[c])]
    return [row[n] for row in m], [row[n + 1:] for row in m]


def main():
    path = sys.argv[1]
    start = int(sys.argv[sys.argv.index('--from') + 1]) if '--from' in sys.argv else 4
    what = sys.argv[sys.argv.index('--what') + 1] if '--what' in sys.argv else 'p50'
    log = os.path.join(path, 'game.log') if os.path.isdir(path) else path
    pat = re.compile(r'A/B phase (\d+) bits (\d+) on \[([^\]]*)\]: (\d+) frames, mean ([\d.]+) ms, median ([\d.]+), '
                     r'p90 ([\d.]+), p95 ([\d.]+), p99 ([\d.]+), ([\d.]+) draws a frame(?:, cpu ms a frame ([^\n]*))?')
    ph, names = {}, {}
    for line in open(log, encoding='utf-8', errors='replace'):
        m = pat.search(re.sub(r'\x1b\[[0-9;]*m', '', line))
        if not m:
            continue
        bits = int(m[2])
        v = {'mean': float(m[5]), 'p50': float(m[6]), 'p95': float(m[8]), 'draws': float(m[10])}
        if m[11]:
            t = m[11].split(';')[0].split()  # the groups; the per-thread list after ';' is for reading
            v.update((a, float(b)) for a, b in zip(t[::2], t[1::2]))
            v['cpu'] = sum(map(float, t[1::2]))
        v = v.get(what)
        if v is None:
            continue
        ph[int(m[1])] = (bits, int(m[4]), v, float(m[10]))
        for b, n in zip([b for b in range(24) if bits >> b & 1], m[3].split()):
            names[b] = n
    if not names:
        sys.exit('no A/B phases in ' + log)
    k = max(names) + 1
    draws = sorted(p[3] for p in ph.values())[len(ph) // 2]
    rows = []
    for n in sorted(ph):
        if n % 2 or n < start or n + 1 not in ph:
            continue
        a, b = ph[n], ph[n + 1]
        # a pair whose scene is another one, or that stalled, says nothing
        # (`--draws`: the switches change the draws themselves)
        if min(a[1], b[1]) < 5 or '--draws' not in sys.argv and (abs(a[3] - b[3]) > 0.15 * draws or abs(a[3] - draws) > 0.35 * draws):
            continue
        x = [(1 if a[0] >> i & 1 else 0) - (1 if b[0] >> i & 1 else 0) for i in range(k)]
        rows.append((x, a[2] - b[2], a[2], b[2]))
    med = sorted(abs(r[1]) for r in rows)[len(rows) // 2] or 1.0
    rows = [r for r in rows if abs(r[1]) < 6 * med]
    # each pair is seen from its first phase: no level, only the switches
    ata = [[sum(r[0][i] * r[0][j] for r in rows) for j in range(k)] for i in range(k)]
    for i in range(k):
        ata[i][i] += 1e-9
    atb = [sum(r[0][i] * r[1] for r in rows) for i in range(k)]
    sol = solve(ata, atb)
    if sol is None or len(rows) <= k:
        sys.exit(f'{len(rows)} pairs for {k} switches: too few')
    beta, inv = sol
    res = [r[1] - sum(x * w for x, w in zip(r[0], beta)) for r in rows]
    s2 = sum(e * e for e in res) / (len(rows) - k)
    level = sorted(r[2] for r in rows)[len(rows) // 2]
    print(f'{what}: {len(rows)} pairs, level {level:.1f} ms, noise of a pair {math.sqrt(s2):.2f} ms')
    for i in sorted(range(k), key=lambda i: beta[i]):
        e = math.sqrt(s2 * inv[i][i])
        print(f'  {beta[i]:+6.2f} ms  +-{e:.2f}  ({beta[i] / e:+5.1f})  {names.get(i, "bit %d" % i)}')


main()
