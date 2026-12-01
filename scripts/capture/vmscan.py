"""Committed memory of a running victory.exe by kind (private, mapped,
image) and by region size, and the largest regions: where the process's
commit goes. Usage: python vmscan.py [pid]"""
import ctypes, ctypes.wintypes as w, subprocess, sys, collections

k = ctypes.WinDLL('kernel32', use_last_error=True)


class MBI(ctypes.Structure):
    _fields_ = [('BaseAddress', ctypes.c_uint64), ('AllocationBase', ctypes.c_uint64),
                ('AllocationProtect', w.DWORD), ('PartitionId', w.WORD), ('RegionSize', ctypes.c_uint64),
                ('State', w.DWORD), ('Protect', w.DWORD), ('Type', w.DWORD)]


k.OpenProcess.restype = w.HANDLE
k.VirtualQueryEx.argtypes = [w.HANDLE, ctypes.c_uint64, ctypes.POINTER(MBI), ctypes.c_size_t]
k.VirtualQueryEx.restype = ctypes.c_size_t
if len(sys.argv) > 1:
    pid = int(sys.argv[1])
else:
    out = subprocess.run(['tasklist', '/fi', 'imagename eq victory.exe', '/fo', 'csv', '/nh'], capture_output=True, text=True).stdout
    pid = int(out.split(',')[1].strip('"'))
h = k.OpenProcess(0x0400 | 0x0010, False, pid)
MEM_COMMIT, KINDS = 0x1000, {0x20000: 'private', 0x40000: 'mapped', 0x1000000: 'image'}
by_kind = collections.Counter()
by_alloc = collections.Counter()
alloc_kind = {}
addr, m = 0, MBI()
while k.VirtualQueryEx(h, addr, ctypes.byref(m), ctypes.sizeof(m)):
    if m.State == MEM_COMMIT:
        kind = KINDS.get(m.Type, hex(m.Type))
        by_kind[kind] += m.RegionSize
        by_alloc[m.AllocationBase] += m.RegionSize
        alloc_kind[m.AllocationBase] = (kind, m.Protect)
    addr = m.BaseAddress + m.RegionSize
    if addr >= 1 << 47:
        break
mb = lambda b: b / 2**20
print('committed by kind: ' + ', '.join('%s %.0f MB' % (k_, mb(v)) for k_, v in by_kind.most_common()))
sizes = collections.Counter()
for base, b in by_alloc.items():
    kind = alloc_kind[base][0]
    bucket = '<1M' if b < 2**20 else '<16M' if b < 2**24 else '<256M' if b < 2**28 else '>=256M'
    sizes[(kind, bucket)] += b
print('by allocation size: ' + ', '.join('%s %s %.0f MB' % (k_[0], k_[1], mb(v)) for k_, v in sorted(sizes.items(), key=lambda x: -x[1])))
area = collections.Counter()
for base, b in by_alloc.items():
    area[(alloc_kind[base][0], 'title (under 0x1000000000)' if base < 0x1000000000 else 'host')] += b
print('by area: ' + ', '.join('%s %s %.0f MB' % (k_[0], k_[1], mb(v)) for k_, v in area.most_common()))
hist = collections.Counter()
for base, b in by_alloc.items():
    if alloc_kind[base][0] == 'private' and base >= 0x1000000000 and 2**20 <= b < 2**28:
        hist[1 << (b.bit_length() - 1)] += 1
print('host private allocations 1-256 MB by size: ' + ', '.join('%d MB x%d' % (sz >> 20, n) for sz, n in sorted(hist.items())))
print('largest allocations:')
for base, b in by_alloc.most_common(15):
    print('  %#x %8.0f MB %s protect %#x' % (base, mb(b), *alloc_kind[base]))


# Host private allocations of 1 MiB and up, by exact size, with the share of
# their pages in the working set (one page each MiB looked at): commit that
# is not in memory still counts against the PC's commit limit.
class WSX(ctypes.Structure):
    _fields_ = [('VirtualAddress', ctypes.c_uint64), ('Attributes', ctypes.c_uint64)]


psapi = ctypes.WinDLL('psapi')
exact = collections.defaultdict(lambda: [0, 0, 0])
for base, b in by_alloc.items():
    if alloc_kind[base][0] != 'private' or base < 0x1000000000 or b < 2**20:
        continue
    n = b >> 20
    arr = (WSX * n)(*[WSX(base + (i << 20), 0) for i in range(n)])
    psapi.QueryWorkingSetEx(h, arr, ctypes.sizeof(arr))
    e = exact[b >> 20]
    e[0] += 1
    e[1] += sum(1 for x in arr if x.Attributes & 1)
    e[2] += n
print('host private allocations of 1 MiB and up, by size (count, share in memory):')
for mbs, (cnt, res, n) in sorted(exact.items(), key=lambda x: -x[0] * x[1][0])[:14]:
    print('  %6d MB x%-4d = %6d MB, %3.0f%% in memory' % (mbs, cnt, mbs * cnt, 100 * res / n))
