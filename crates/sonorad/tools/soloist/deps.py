"""Resolves a package's Depends recursively in Ubuntu Packages indexes: prints name, file, size."""
import gzip, re, sys
pkgs = {}
for path in sys.argv[1].split(','):
    with gzip.open(path, 'rt', encoding='utf-8', errors='replace') as f:
        for block in f.read().split('\n\n'):
            d = {}
            key = None
            for line in block.split('\n'):
                if line.startswith(' ') and key:
                    d[key] += ' ' + line.strip()
                elif ':' in line:
                    key, v = line.split(':', 1)
                    d[key] = v.strip()
            if d.get('Package'):
                pkgs[d['Package']] = d   # later files (updates) win
skip = set(sys.argv[3].split(',')) if len(sys.argv) > 3 else set()
seen, order = set(), []
def walk(name):
    if name in seen or name in skip:
        return
    seen.add(name)
    d = pkgs.get(name)
    if not d:
        print('MISSING', name, file=sys.stderr); return
    for alt in re.split(r',\s*', d.get('Pre-Depends', '') + (',' if d.get('Pre-Depends') else '') + d.get('Depends', '')):
        alt = alt.strip()
        if not alt:
            continue
        first = alt.split('|')[0].strip()
        walk(re.sub(r'[\s(:].*$', '', first))
    order.append(name)
for n in sys.argv[2].split(','):
    walk(n)
total = 0
for n in order:
    d = pkgs[n]; total += int(d['Size'])
    print(n, d['Filename'], d['Size'])
print('TOTAL', total, file=sys.stderr)
