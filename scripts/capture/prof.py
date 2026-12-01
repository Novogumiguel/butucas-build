"""Aggregate a samply (Firefox processed) profile for one process:
per-thread sample counts, then self and inclusive samples per function
(victory.exe symbolized with llvm-symbolizer, other modules by name)."""
import gzip, json, subprocess, sys, collections

path, proc = sys.argv[1], sys.argv[2]
exe_pdb = sys.argv[3]  # path of victory.exe for symbolization
p = json.load(gzip.open(path))
libs = p['libs']
threads = [t for t in p['threads'] if t.get('processName', '').lower().startswith(proc)]

def col(table, name):
    return table[name] if name in table else table['data']

per_thread = []
self_c = collections.Counter()
incl_c = collections.Counter()
thread_self = {}
addrs = set()
for t in threads:
    samples = t['samples']
    stacks = samples['stack']
    weights = [w or 0 for w in samples['threadCPUDelta']]
    st = t['stackTable']; ft = t['frameTable']; fn = t['funcTable']; rt = t['resourceTable']; sa = t['stringArray']
    n = sum(w for s, w in zip(stacks, weights) if s is not None)
    per_thread.append((n, t['name'], t['tid']))
    def key(frame):
        func = ft['func'][frame]
        res = fn['resource'][func]
        lib = rt['lib'][res] if res is not None and res >= 0 else None
        libname = libs[lib]['name'] if lib is not None else '?'
        addr = ft['address'][frame]
        if libname.lower() == 'victory.exe' and addr is not None and addr >= 0:
            addrs.add(addr)
            return ('V', addr)
        return ('L', libname + '!' + sa[fn['name'][func]])
    cache = {}
    tself = collections.Counter()
    for s, w in zip(stacks, weights):
        if s is None:
            continue
        seen = set()
        first = True
        while s is not None:
            k = cache.get(('f', s))
            if k is None:
                k = key(st['frame'][s]); cache[('f', s)] = k
            if first:
                self_c[k] += w; tself[k] += w; first = False
            if k not in seen:
                incl_c[k] += w; seen.add(k)
            s = st['prefix'][s]
    thread_self[t['tid']] = tself

# symbolize victory addresses (relative to image)
names = {}
addrs = sorted(addrs)
if addrs:
    out = subprocess.run([r'C:\Program Files\LLVM\bin\llvm-symbolizer.exe', '--obj=' + exe_pdb, '--functions=short',
                          '--relative-address'],
                         input='\n'.join(hex(a) for a in addrs), capture_output=True, text=True)
    print('symbolizer stderr:', out.stderr[:300]); out = out.stdout
    blocks = out.strip().split('\n\n')
    for a, b in zip(addrs, blocks):
        names[a] = b.split('\n')[0]

def name(k):
    return names.get(k[1], hex(k[1])) if k[0] == 'V' else k[1]

def merge(c):
    m = collections.Counter()
    for k, v in c.items():
        m[name(k)] += v
    return m

total = sum(n for n, _, _ in per_thread) or 1
print('threads by samples (total %d):' % total)
for n, nm, tid in sorted(per_thread, reverse=True)[:16]:
    print('  %6d %s %s' % (n, tid, nm))
print('\nself, top 45:')
for k, v in merge(self_c).most_common(45):
    print('  %6d %5.1f%%  %s' % (v, 100 * v / total, k[:150]))
print('\ninclusive, top 70:')
for k, v in merge(incl_c).most_common(70):
    print('  %6d %5.1f%%  %s' % (v, 100 * v / total, k[:150]))
for n, nm, tid in sorted(per_thread, reverse=True)[:3]:
    print('\nself in thread %s (%d):' % (tid, n))
    for k, v in merge(thread_self[tid]).most_common(20):
        print('  %6d %5.1f%%  %s' % (v, 100 * v / n, k[:150]))
