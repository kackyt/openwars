"""人間の砲台の降ろし先と、その手番に選べた他の降ろし先候補の特徴を比べる。

人間ログ battle_map20_v200_vs_human.jsonl の最後の通し対局（991行目以降）を使う。
TurnSnapshot(t, 2) は人間の手番 t の開始時点の盤面。その手番の人間の行動を降ろす直前まで
再生して占有を更新し、輸送車の開始位置から移動力5で止まれるマスの隣を降ろし先候補とする。
"""
import os as _os, sys as _sys
HERE = _os.path.dirname(_os.path.abspath(__file__))
OUT = _os.path.join(_os.getcwd(), '.tmp', 'artillery_destination')
_os.makedirs(OUT, exist_ok=True)
if HERE not in _sys.path:
    _sys.path.insert(0, HERE)
import csv, heapq, json, sys
from hexlib import dist

ROOT = 'engine/src/resources/master_data/'
EN = {'Infantry': '軽歩兵', 'Mech': '重歩兵', 'Recon': '装甲車', 'Tank': '軽戦車', 'MdTank': '中戦車',
      'HeavySpGun': '重自走砲', 'Rockets': 'ロケットランチャー', 'Artillery': '砲台', 'SupplyTruck': '補給輸送車'}
units = {r['名前']: r for r in csv.DictReader(open(ROOT + 'unit.csv', encoding='utf8'))}
wrows = list(csv.reader(open(ROOT + 'weapon.csv', encoding='utf8')))
whead = wrows[0]
weapons = {r[0]: r for r in wrows[1:]}
mrows = list(csv.reader(open(ROOT + 'movement.csv', encoding='utf8')))
mhead = mrows[0]
movecost = {r[0]: dict(zip(mhead[1:], map(int, r[1:]))) for r in mrows[1:]}
grid = [list(map(int, l.split(','))) for l in open(ROOT + 'map/map_20.csv', encoding='utf8') if l.strip()]
H, W = len(grid), len(grid[0])
TER = {6: '道路', 7: '橋', 8: '平地', 9: '川', 10: '森', 11: '山', 12: '海'}
DEF = {'首都': 50, '都市': 15, '工場': 20, '道路': 0, '橋': 0, '平地': 5, '川': 10, '森': 20, '山': 40, '海': 0}


def terrain(c):
    v = grid[c[1]][c[0]]
    if v in TER:
        return TER[v]
    return {1: '首都', 2: '都市', 3: '工場'}[v % 100]


def owner_prop(c):
    v = grid[c[1]][c[0]]
    return v // 100 if v >= 100 else 0


def nbrs(c):
    x, y = c
    for dx in (-1, 0, 1):
        for dy in (-1, 0, 1):
            n = (x + dx, y + dy)
            if n != c and 0 <= n[0] < W and 0 <= n[1] < H and dist(c, n) == 1:
                yield n


def weapon_of(name):
    u = units[name]
    return [weapons[w] for w in (u['武器1'], u['武器2']) if w]


def base_dmg(att, dfn):
    best = 0
    for w in weapon_of(att):
        v = w[whead.index(dfn)]
        if v not in ('-', ''):
            best = max(best, int(v))
    return best


def wrange(name):
    ws = weapon_of(name)
    return (int(ws[0][3]), int(ws[0][4])) if ws else (0, 0)


def reach(start, name, budget, blocked):
    """移動コストの最短距離。blocked は通れない（敵の居る）マス。"""
    mt = units[name]['移動タイプ']
    best = {start: 0}
    q = [(0, start)]
    while q:
        d, c = heapq.heappop(q)
        if d > best[c]:
            continue
        for n in nbrs(c):
            if n in blocked:
                continue
            nd = d + movecost[mt][terrain(n)]
            if nd <= budget and nd < best.get(n, 99):
                best[n] = nd
                heapq.heappush(q, (nd, n))
    return best


GUN = '砲台'
RMIN, RMAX = wrange(GUN)
HEAVY = ('中戦車', '重自走砲', '重戦車')


def shot_value(e):
    return base_dmg(GUN, e['t']) * int(units[e['t']]['コスト']) * e['hp'] // 10000


def features(cell, enemies, own, occ):
    inr = [e for e in enemies if RMIN <= dist(cell, e['p']) <= RMAX]
    vals = [shot_value(e) for e in inr]
    near = min(dist(cell, e['p']) for e in enemies)
    ne = min(enemies, key=lambda e: (dist(cell, e['p']), e['p'][1], e['p'][0]))
    reach_ne = dist(cell, ne['p'])
    screened = any(o['t'] not in ('砲台', '補給輸送車', '重自走砲', 'ロケットランチャー')
                   and dist(cell, o['p']) < reach_ne and dist(o['p'], ne['p']) < reach_ne for o in own)
    # 脅威: 直接部隊は隣へ止まれるか（自軍部隊のマスは通れない）、間接は今の射程内のみ
    dmg = 0
    tdef = DEF[terrain(cell)]
    blocked_for_enemy = {o['p'] for o in own}
    for e in enemies:
        lo, hi = wrange(e['t'])
        d = dist(cell, e['p'])
        if lo >= 2:
            if lo <= d <= hi:
                dmg += base_dmg(e['t'], GUN) * e['hp'] // 100 * (100 - tdef) // 100
        elif d <= int(units[e['t']]['移動力']) + 1:
            r = e.get('_reach')
            if r is None:
                r = e['_reach'] = reach(e['p'], e['t'], int(units[e['t']]['移動力']), blocked_for_enemy)
            if any(n in r and (n == e['p'] or n not in occ) for n in nbrs(cell)):
                dmg += base_dmg(e['t'], GUN) * e['hp'] // 100 * (100 - tdef) // 100
    # 次の手番に射程へ入りうる重戦力（射程+2 以内）
    heavy_soon = sum(1 for e in enemies if e['t'] in HEAVY and dist(cell, e['p']) <= RMAX + 2)
    return dict(
        n=len(inr), heavy=sum(1 for e in inr if e['t'] in HEAVY),
        maxv=max(vals, default=0), sumv=sum(vals), near=near, scr=screened, dmg=min(dmg, 100),
        heavy_soon=heavy_soon, vals=sorted(vals, reverse=True),
    )


ev = [json.loads(l) for l in open(_os.path.join(HERE,'data','battle_map20_v200_vs_human.jsonl'), encoding='utf8')][991:]
snaps = {(e['turn'], e['player']): e for e in ev if e['event'] == 'TurnSnapshot'}
utype = {e['entity']: e['unit_type'] for e in ev if e['event'] == 'UnitProduced'}


def board_at(turn, upto_index):
    """手番 turn の人間の開始盤面に、upto_index までの人間の行動を反映した盤面。"""
    s = snaps[(turn, 2)]
    pos = {u['entity_index']: dict(p=(u['x'], u['y']), t=EN[u['unit_type']], hp=u['hp'], pl=u['player'],
                                   ammo=u['ammo1'], loaded=False) for u in s['units']}
    start = ev.index(s)
    for e in ev[start + 1:upto_index]:
        k = e['event']
        if k == 'UnitMoved' and e['entity'] in pos:
            pos[e['entity']]['p'] = tuple(e['to'])
        elif k == 'UnitDestroyed':
            pos.pop(e['entity'], None)
        elif k == 'UnitLoaded' and e['cargo'] in pos:
            pos[e['cargo']]['loaded'] = True
        elif k == 'UnitUnloaded' and e['cargo'] in pos:
            pos[e['cargo']]['loaded'] = False
            pos[e['cargo']]['p'] = (e['x'], e['y'])
        elif k == 'UnitAttacked':
            for side, hp in (('defender', 'defender_hp_after'), ('attacker', 'attacker_hp_after')):
                if e[side] in pos and e.get(hp) is not None:
                    pos[e[side]]['hp'] = e[hp]
    return pos


def main():
    rows = []
    for i, e in enumerate(ev):
        if not (e['event'] == 'UnitUnloaded' and e['player'] == 2):
            continue
        s = snaps[(e['turn'], 2)]
        start_units = {u['entity_index']: u for u in s['units']}
        if utype.get(e['cargo']) != 'Artillery':
            continue
        t = e['turn']
        tr = e['transport']
        tr_start = (start_units[tr]['x'], start_units[tr]['y'])
        pos = board_at(t, i)
        gun_from = None
        # 積荷の砲台がこの手番に乗り込む前の位置（手番の開始時の位置）
        gs = start_units.get(e['cargo'])
        gun_from = (gs['x'], gs['y']) if gs else None
        enemies = [u for u in pos.values() if u['pl'] == 1]
        own = [u for k, u in pos.items() if u['pl'] == 2 and not u['loaded'] and k not in (tr, e['cargo'])]
        r_gun_from = gun_from
        occ = {u['p'] for u in pos.values() if not u['loaded']} - {pos[tr]['p']}
        blocked = {u['p'] for u in enemies}
        r = reach(tr_start, '補給輸送車', int(units['補給輸送車']['移動力']), blocked)
        stops = [c for c in r if c not in occ or c == tr_start]
        cands = set()
        for c in stops:
            for n in nbrs(c):
                if n not in occ and movecost['砲台'][terrain(n)] < 99 and n not in blocked:
                    cands.add(n)
        chosen = (e['x'], e['y'])
        cands.add(chosen)
        feats = {c: features(c, enemies, own, occ) for c in cands}
        rows.append(dict(turn=t, cargo=e['cargo'], gun_from=gun_from, tr_start=tr_start, chosen=chosen,
                         feats=feats))
    return rows


if __name__ == '__main__':
    rows = main()
    json.dump([dict(r, feats={f'{k[0]},{k[1]}': v for k, v in r['feats'].items()},
                    chosen=list(r['chosen']), gun_from=r['gun_from'] and list(r['gun_from']), tr_start=list(r['tr_start']))
               for r in rows], open(_os.path.join(OUT,'site_features.json'), 'w', encoding='utf8'))
    for r in rows:
        f = r['feats'][r['chosen']]
        print(f"T{r['turn']} gun{r['cargo']} {r['gun_from']}->{r['chosen']} 候補{len(r['feats'])} chosen={f}")
