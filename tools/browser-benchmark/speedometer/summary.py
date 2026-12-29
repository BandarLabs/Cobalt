import json
from pathlib import Path
from statistics import median
import sys

folder = Path(sys.argv[1])
def rows(which, mode):
    data = [json.loads(l) for l in (folder / f"{which}.{mode}.jsonl").read_text().splitlines()]
    assert len(data) == (1 if mode == 'audit' else 4)
    assert all('error' not in row and row['mode'] == mode for row in data)
    return data

manifest = set()
data = {}
for version in ['A', 'B']:
    engine = set()
    for mode in ['timing','audit','style']:
        runs = data[version,mode] = rows(version,mode)
        for row in runs:
            engine.add(row['engine'])
            manifest.add(row['manifest'])
    assert len(engine) == 1
    print(version,engine.pop())
assert len(manifest) == 1
print('manifest',next(iter(manifest)))
a,b = data['A','timing'],data['B','timing']
assert a[0]['engine'] != b[0]['engine']
names = set(a[0]['result'][0]['suites'])
assert len(names) == 20
assert all(r['rounds']==len(r['result'])==3 and all(set(t['suites']) == names for t in r['result']) for r in a+b)
def show(label,x,y):
    m,n = median(x),median(y)
    print(f'{label:40} {m:10.3f} {n:10.3f} {100*(n/m-1):+7.2f}%')
print('Score A', [round(r['score'], 3) for r in a])
print('Score B', [round(r['score'], 3) for r in b])
print(f'{"Median":40} {"A":>10} {"B":>10} {"Change":>8}')
show('Speedometer (higher is better)',*[ [r['score'] for r in group] for group in (a,b)])
for mode in ['timing','style']:
    groups = [data[v,mode] for v in ['A','B']]
    if all('millionInstructionsPerRound' in r for g in groups for r in g):
        show(mode+' M page instructions per iteration', *[[r['millionInstructionsPerRound'] for r in g] for g in groups])
    if mode == 'style':
        show('Checkbox changes (ms)', *[[r['result']['ms'] for r in g] for g in groups])
for name in sorted(names):
    show(name+' (ms)', *[[t['suites'][name] for r in g for t in r['result']] for g in (a,b)])
if (folder/'C.timing.jsonl').exists():
    c = rows('C','timing')
    assert all(r['manifest'] in manifest and not r['absent'] for r in c+rows('C','audit'))
    assert all(set(t['suites']) == names for r in c for t in r['result'])
    print('Chrome', c[0]['engine'], [round(r['score'],3) for r in c], 'median', round(median(r['score'] for r in c),3))
    print('Workload, patched ms, Chrome ms, ratio (exploratory)')
    def typical(group, name):
        return median(t['suites'][name] for r in group for t in r['result'])
    gaps = [(name,typical(b,name),typical(c,name)) for name in names]
    for name,x,y in sorted(gaps,key=lambda row:row[1]/row[2],reverse=True):
        print(f'{name:40} {x:10.3f} {y:10.3f} {x/y:7.2f}x')
