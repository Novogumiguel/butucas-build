"""Prints the VICTORY_* defaults that the three launchers do not agree on:
Play-VIctory.cmd, apps/victory/src/play.rs (SETTINGS) and scripts/play-foxhound.ps1.
Run from anywhere: python -I scripts/launcher-diff.py. Changes nothing.

A default read from a conditional line of the cmd file (for example one that
applies only when VICTORY_BVH_BUILDER is 1) is shown with the condition."""
import os, re

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..')


def text(*p):
    return open(os.path.join(ROOT, *p), encoding='utf-8', errors='replace').read()


def cmd():
    out = {}
    for l in text('Play-VIctory.cmd').splitlines():
        if l.lstrip().lower().startswith('rem'):
            continue
        m = re.search(r'if not defined (VICTORY_\w+) set "\1=([^"]*)"', l)
        if not m:
            continue
        cond = re.match(r'\s*if (?!not defined)(.+?) if not defined', l)
        out[m.group(1)] = m.group(2) + (' [only if %s]' % cond.group(1) if cond else '')
    return out


def rust():
    body = re.search(r'const SETTINGS[^=]*=\s*&\[(.*?)\n\];', text('apps', 'victory', 'src', 'play.rs'), re.S).group(1)
    body = re.sub(r'//[^\n]*', '', body)
    return dict(re.findall(r'\(\s*"(VICTORY_\w+)"\s*,\s*"([^"]*)"\s*\)', body))


def ps1():
    src = text('scripts', 'play-foxhound.ps1')
    body = re.search(r'\$settings\s*=\s*@\{(.*?)\n\}', src, re.S).group(1)
    body = re.sub(r'#[^\n]*', '', body)
    return dict(re.findall(r"(VICTORY_\w+)\s*=\s*'([^']*)'", body))


srcs = [('cmd', cmd()), ('play.rs', rust()), ('foxhound.ps1', ps1())]
for n, d in srcs:
    print('%s: %d defaults' % (n, len(d)))
names = sorted(set().union(*[d.keys() for _, d in srcs]))
rows = [(k, [d.get(k) for _, d in srcs]) for k in names]
rows = [r for r in rows if len(set(r[1])) > 1]
print('\n%d of %d switches differ (- = not set there)\n' % (len(rows), len(names)))
w = max([len(k) for k, _ in rows] + [6])
print('%-*s  %-28s %-14s %s' % (w, 'switch', 'cmd', 'play.rs', 'foxhound.ps1'))
for k, v in rows:
    print('%-*s  %-28s %-14s %s' % ((w, k) + tuple(x if x is not None else '-' for x in v)))
