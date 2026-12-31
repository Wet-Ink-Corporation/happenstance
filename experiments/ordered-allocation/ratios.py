"""Each arm against the mean of the two shipped runs either side of it."""
import csv, collections, statistics as st, sys
r = collections.defaultdict(list)
for x in csv.DictReader(open(sys.argv[1])): r[x['workload'], int(x['clients']), x['rep']].append(x)
out = collections.defaultdict(list)
for (w, c, _), v in r.items():
    n = [float(x['rows_per_s']) for x in v]; ship = n[::2]
    for i in range(1, len(v), 2): out[w, c, v[i]['arm']].append((n[i], 2 * n[i] / (n[i-1] + n[i+1])))
    out[w, c, 'shipped'].append((st.mean(ship), max(ship) / min(ship)))
print('workload,clients,arm,runs,rows_per_s,ratio_median,ratio_min,ratio_max')  # for shipped: drift, max/min
for (w, c, a), v in sorted(out.items()):
    q = [y for _, y in v]
    print(f'{w},{c},{a},{len(v)},{st.median(x for x, _ in v):.0f},{st.median(q):.3f},{min(q):.3f},{max(q):.3f}')
