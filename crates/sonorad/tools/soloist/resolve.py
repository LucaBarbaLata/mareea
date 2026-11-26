"""Prints the pool path of the newest version of each package named on the command line."""
import gzip, sys
best = {}
for path in sys.argv[1].split(','):
    with gzip.open(path, 'rt', encoding='utf-8', errors='replace') as f:
        block = {}
        for line in f.read().split('\n') + ['']:
            if not line.strip():
                if block.get('Package'):
                    best.setdefault(block['Package'], []).append(block)
                block = {}
                continue
            if ':' in line and not line.startswith(' '):
                k, v = line.split(':', 1)
                block[k] = v.strip()
for name in sys.argv[2:]:
    blocks = best.get(name)
    if not blocks:
        print('MISSING', name); continue
    print(blocks[-1]['Filename'], blocks[-1]['Version'])
