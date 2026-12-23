"""observe.patch 適用版の出力から、機体ごとの帰投診断の履歴を読む（crash_cause.py が使う）。"""
import glob
import json
from collections import defaultdict
from pathlib import Path

def read(root):
    """局名 -> 診断行（AIR_RETURN と ACTION、発行順）。局の境目は T1 の Turn 行。"""
    out = {}
    for index in sorted(glob.glob(f'{root}/logs/servers/*.stderr.index')):
        names = open(index, encoding='utf8').read().split()
        games = []
        for line in open(index[:-5] + 'log', encoding='utf8', errors='replace'):
            for tag in ('AIR_RETURN ', 'ACTION '):
                if line.startswith(tag):
                    e = json.loads(line[len(tag):])
                    e['tag'] = tag.strip()
                    if tag == 'AIR_RETURN ' and e['kind'] == 'Turn' and e['turn'] == 1:
                        games.append([])
                    games[-1].append(e)
        for n, g in zip(names, games, strict=True):
            assert n not in out
            out[n] = g
    return out


def side(name):
    return 1 if '_V4-V200_' in name else 2


def units(root):
    logs = read(root)
    for name, events in sorted(logs.items()):
        f = glob.glob(f'{root}/games/*/{name}.json')
        assert len(f) == 1
        row = json.loads(Path(f[0]).read_text(encoding='utf8'))['results'][0]
        assert not row['error']
        yield name, events, row


def history(events, uid):
    """機体の手番ごとの {start, cmds, layers}。Boardは乗る側の命令だが機体で記録される。"""
    h = defaultdict(lambda: dict(start=None, cmds=[], layers=[]))
    for e in events:
        if e['tag'] == 'ACTION':
            if e['unit'] == uid:
                h[e['turn']]['layers'].append(e['layer'])
        elif e.get('unit') == uid:
            if e['kind'] == 'Start':
                h[e['turn']]['start'] = e
            else:
                h[e['turn']]['cmds'].append(e)
    return h
