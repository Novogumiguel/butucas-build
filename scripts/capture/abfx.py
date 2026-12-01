"""Compare alternating A/B phases with similar draw counts and enough frames.

Usage: python -I abfx.py <capture directory or game.log> [--window-only]
       [--from N] [--draw-tolerance 0.10] [--min-frames 5] [--min-pairs 40]

Each comparison is one off/on pair in the same cycle. The capture's fixed
window can be used to exclude earlier gameplay, at the cost of fewer pairs.
"""
import argparse
from datetime import datetime
import os
import re
import statistics


def analyse(path, first=None, tolerance=0.10, min_frames=5, min_draws=1000,
            min_pairs=40, window_only=False, phase_seconds=2.0, bracketed=False):
    log = os.path.join(path, 'game.log') if os.path.isdir(path) else path
    pattern = re.compile(
        r'A/B phase (\d+) bits (\d+) on \[([^\]]*)\]: (\d+) frames, '
        r'mean ([\d.]+) ms, median ([\d.]+), p90 ([\d.]+)'
        r'(?:, p95 ([\d.]+), p99 ([\d.]+))?')
    draws_pattern = re.compile(r'([\d.]+) draws a frame')
    phases, names, world = {}, {}, []
    for line in open(log, encoding='utf-8', errors='replace'):
        clean = re.sub(r'\x1b\[[0-9;]*m', '', line)
        match = pattern.search(clean)
        if match is None:
            continue
        number, bits = int(match[1]), int(match[2])
        draws_match = draws_pattern.search(clean)
        draws = float(draws_match[1]) if draws_match else 0.0
        stamp = None
        try:
            stamp = datetime.fromisoformat(clean.split()[0].replace('Z', '+00:00')).timestamp()
        except (ValueError, IndexError):
            pass
        phases[number] = (
            bits, int(match[4]), float(match[6]), float(match[7]), draws, stamp,
            float(match[8]) if match[8] else None,
            float(match[9]) if match[9] else None,
        )
        if draws >= min_draws:
            world.append(number)
        set_bits = [bit for bit in range(8) if bits >> bit & 1]
        for bit, name in zip(set_bits, match[3].split()):
            names[bit] = name
    if not phases:
        raise ValueError('no A/B phases in ' + log)
    if first is None and world:
        first = min(world) + 5
    if first is None:
        mid = statistics.median(p[2] for p in phases.values())
        late = [n for n, p in phases.items() if p[2] > 1.3 * mid or p[2] < 0.6 * mid]
        first = max(late) + 1 if late else 0

    window = None
    if window_only:
        folder = path if os.path.isdir(path) else os.path.dirname(path)
        with open(os.path.join(folder, 'window'), encoding='ascii') as file:
            window = tuple(map(float, file.read().split()))
        if len(window) != 2:
            raise ValueError('capture window needs start and end timestamps')

    included = [p[2] for n, p in phases.items() if n >= first]
    if not included:
        raise ValueError('no phases after the selected start')
    print('phases %d..%d (%d), median %.1f ms; draw tolerance %.0f%%, min %d frames/phase%s' %
          (first, max(phases), len(included), statistics.median(included),
           100 * tolerance, min_frames, ', fixed window only' if window else ''))
    period = 1 << (max(names) + 1) if names else 2
    if bracketed and period != 2:
        raise ValueError('--bracketed requires exactly one A/B switch')
    for bit in sorted(names):
        differences, tails, tails95, tails99 = [], [], [], []
        reasons = {'draws': 0, 'frames': 0, 'window': 0}
        raw = 0
        for number, off in phases.items():
            bits = off[0]
            if number < first or bits >> bit & 1:
                continue
            mate = number + (1 << bit)
            on = phases.get(mate)
            if on is None or on[0] != bits | (1 << bit) or mate // period != number // period:
                continue
            following = phases.get(mate + 1) if bracketed else None
            raw += 1
            if bracketed and (following is None or following[0] != bits):
                continue
            compared = (off, on, following) if following else (off, on)
            if min(p[1] for p in compared) < min_frames:
                reasons['frames'] += 1
                continue
            if min(p[4] for p in compared) < min_draws or any(
                abs(p[4] - on[4]) > tolerance * max(p[4], on[4]) for p in compared
            ):
                reasons['draws'] += 1
                continue
            if window and any(p[5] is None or p[5] - phase_seconds < window[0] or p[5] > window[1] for p in compared):
                reasons['window'] += 1
                continue
            reference = lambda index: (off[index] + following[index]) / 2 if following else off[index]
            differences.append(on[2] - reference(2))
            tails.append(on[3] - reference(3))
            if all(p[6] is not None for p in compared):
                tails95.append(on[6] - reference(6))
            if all(p[7] is not None for p in compared):
                tails99.append(on[7] - reference(7))
        if not differences:
            print('%s: no comparable pairs (%d candidates, %s rejected)' % (names[bit], raw, reasons))
            continue
        median = statistics.median(differences)
        sd = statistics.stdev(differences) if len(differences) > 1 else 0.0
        verdict = 'enough pairs to evaluate' if len(differences) >= min_pairs else 'INSUFFICIENT pairs'
        p95p99 = (', p95 median %+.2f, p99 median %+.2f' %
                  (statistics.median(tails95), statistics.median(tails99))) if tails95 and tails99 else ''
        print('%s: %s mean %+.2f ms, median %+.2f ms, sd %.2f, p90 median %+.2f%s; '
              '%d/%d pairs better; %d candidates, %s rejected; %s (need %d)' %
              (names[bit], 'on-minus-bracketing-off' if bracketed else 'on-off',
               statistics.mean(differences), median, sd, statistics.median(tails),
               p95p99, sum(d < 0 for d in differences), len(differences), raw, reasons, verdict, min_pairs))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('path')
    parser.add_argument('--from', dest='first', type=int)
    parser.add_argument('--draw-tolerance', type=float, default=0.10)
    parser.add_argument('--min-frames', type=int, default=5)
    parser.add_argument('--min-draws', type=int, default=1000)
    parser.add_argument('--min-pairs', type=int, default=40)
    parser.add_argument('--window-only', action='store_true')
    parser.add_argument('--bracketed', action='store_true',
                        help='compare each ON phase with the mean of the OFF phases before and after it (one switch)')
    parser.add_argument('--phase-seconds', type=float, default=2.0)
    args = parser.parse_args()
    if not 0 <= args.draw_tolerance <= 1:
        parser.error('draw tolerance must be between 0 and 1')
    try:
        analyse(args.path, args.first, args.draw_tolerance, args.min_frames,
                args.min_draws, args.min_pairs, args.window_only, args.phase_seconds, args.bracketed)
    except (OSError, ValueError) as error:
        parser.error(str(error))
