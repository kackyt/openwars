"""砲台以外の部隊の攻撃の効率を、分岐（AI）と人間ログで兵種ごとに分解して比べる。

使い方（リポジトリ直下から。分岐は攻撃側の HP と位置を記録する branch_sim で回したもの）:

    python3 scripts/artillery_destination/branch_attack_efficiency.py forced

比べる範囲: branch_gun_contribution.py と同じ運搬 15 回の窓（積んだ次のラウンドから人間が降ろした 3 ラウンド後か R34）。
窓が重なる運搬があるので、同じラウンドを重複して数える（AI と人間で同じように重複するので、比率は比べられる）。
生産を両軍とも人間ログの購入に固定した分岐（branch_foot_plan.py の FORCED）で比べる前提。

兵種ごとに出すもの（P2 の砲台以外。1 攻撃あたり）:
- 攻撃回数、部隊×ラウンドあたりの攻撃回数
- 攻撃側の HP（攻撃前）、相手の HP（攻撃前）、ダメージ、ダメージの価値（HP/100 × 相手の生産コスト）、撃破の割合
- 反撃で受けたダメージ、攻撃した場所と相手の居る場所の地形効果（%）
- 撃った相手の兵種の内訳
"""
import collections
import glob
import json
import sys

sys.path.insert(0, 'scripts/artillery_destination')
from branch_gun_contribution import EXTRA, H, JA, TRIPS, value  # noqa: E402
from branch_other_units import human_events  # noqa: E402

EN = {ja: en for en, ja in JA.items()}
# 地形効果（%）。landscape.csv の「地形効果」。マップの ID は 100 の位が持ち主、下 2 桁が地形。
DEFENSE_BY_ID = {}
for line in open('engine/src/resources/master_data/landscape.csv', encoding='utf8').read().splitlines()[1:]:
    f = line.split(',')
    DEFENSE_BY_ID[int(f[0])] = int(f[3])
# エンジンの地形名（Debug 表記）→ 地形効果
DEFENSE_BY_NAME = {'Capital': 50, 'City': 15, 'Factory': 20, 'Airport': 15, 'Port': 15, 'Road': 0, 'Bridge': 0,
                   'Plains': 5, 'River': 10, 'Forest': 20, 'Mountain': 40, 'Sea': 0, 'Shoal': 0}
MAP = [[int(v) for v in line.split(',')] for line in
       open('engine/src/resources/master_data/map/map_20.csv').read().split()]


def defense_at(x, y):
    return DEFENSE_BY_ID.get(MAP[y][x] % 100, 0)


def human_attack_rows():
    """人間ログの攻撃（位置は手番の盤面と移動のイベントから追う）。"""
    pos, kind = {}, {}
    rows = []
    for e in human_events():
        ev = e['event']
        if ev == 'TurnSnapshot':
            for u in e['units']:
                pos[u['entity_index']] = (u['x'], u['y'])
                kind[u['entity_index']] = u['unit_type']
        elif ev == 'UnitProduced':
            pos[e['entity']] = (e['x'], e['y'])
            kind[e['entity']] = e['unit_type']
        elif ev == 'UnitMoved':
            pos[e['entity']] = tuple(e['to'])
        elif ev == 'UnitUnloaded':
            pos[e['cargo']] = (e['x'], e['y'])
        elif ev == 'UnitAttacked':
            a, d = pos.get(e['attacker']), pos.get(e['defender'])
            rows.append({
                'round': e['turn'], 'player': e['player'],
                'attacker_type': kind.get(e['attacker'], '?'), 'defender_type': kind.get(e['defender'], '?'),
                'damage_dealt': e['damage_dealt'], 'counter': e['counter_damage_dealt'] or 0,
                'attacker_hp_before': e['attacker_hp_before'], 'defender_hp_before': e['defender_hp_before'],
                'killed': e['defender_hp_after'] == 0,
                'attacker_def': defense_at(*a) if a else None, 'defender_def': defense_at(*d) if d else None,
            })
    return rows


def ai_attack_rows(res):
    rows = []
    for a in res['attacks']:
        rows.append({
            'round': a['round'], 'player': a['player'],
            'attacker_type': a['attacker_type'], 'defender_type': a['defender_type'],
            'damage_dealt': a['damage_dealt'], 'counter': a['counter_damage_dealt'] or 0,
            'attacker_hp_before': a.get('attacker_hp_before'), 'defender_hp_before': a['defender_hp_before'],
            'killed': a['defender_hp_after'] == 0,
            'attacker_def': DEFENSE_BY_NAME.get(a['attacker_at'][2]) if a.get('attacker_at') else None,
            'defender_def': DEFENSE_BY_NAME.get(a['defender_at'][2]) if a.get('defender_at') else None,
        })
    return rows


def unit_rounds(history, lo, hi):
    """窓 [lo, hi] の P2 の兵種ごとの部隊×ラウンド（積まれていない部隊）。"""
    c = collections.Counter()
    for s in history:
        if lo <= s['turn'] <= hi:
            for u in s['units']:
                if u['player_id'] == 2 and not u['transporting_by']:
                    c[EN.get(u['unit_type'], u['unit_type'])] += 1
    return c


def tally(rows, lo, hi, acc, weight):
    """窓 [lo, hi] の P2 の砲台以外の攻撃を兵種ごとに足す（weight は seed 平均の重み）。"""
    for r in rows:
        if not lo <= r['round'] <= hi or r['player'] != 2 or r['attacker_type'] == 'Artillery':
            continue
        t = acc[r['attacker_type']]
        t['n'] += weight
        t['atk_hp'] += r['attacker_hp_before'] * weight
        t['def_hp'] += r['defender_hp_before'] * weight
        t['dmg'] += r['damage_dealt'] * weight
        t['val'] += value(r['defender_type'], r['damage_dealt']) / 1000 * weight
        t['kill'] += r['killed'] * weight
        t['counter'] += r['counter'] * weight
        if r['attacker_def'] is not None:
            t['atk_def'] += r['attacker_def'] * weight
            t['atk_def_n'] += weight
        if r['defender_def'] is not None:
            t['def_def'] += r['defender_def'] * weight
            t['def_def_n'] += weight
        t['vs:' + r['defender_type']] += weight


def losses(rows, lo, hi, acc, weight):
    """窓 [lo, hi] に P1 の攻撃で P2 が失った部隊（兵種ごと）。"""
    for r in rows:
        if lo <= r['round'] <= hi and r['player'] == 1 and r['killed']:
            acc[r['defender_type']]['lost'] += weight


def report(tag):
    ai, hu = collections.defaultdict(collections.Counter), collections.defaultdict(collections.Counter)
    ur_ai, ur_h = collections.Counter(), collections.Counter()
    h_rows = human_attack_rows()
    h_hist = [H[t] for t in sorted(H)]
    for gun, F, dr, _ in TRIPS:
        hi = min(dr + EXTRA, 34)
        paths = sorted(glob.glob(f'.tmp/art20/{tag}_s*/g{gun}_f{F}/seed0.json'))
        for path in paths:
            res = json.load(open(path))['results'][0]
            rows = ai_attack_rows(res)
            w = 1 / len(paths)
            tally(rows, F, hi, ai, w)
            losses(rows, F, hi, ai, w)
            for k, v in unit_rounds(res['strategic_history'], F, hi).items():
                ur_ai[k] += v * w
        tally(h_rows, F, hi, hu, 1)
        losses(h_rows, F, hi, hu, 1)
        ur_h += unit_rounds(h_hist, F, hi)

    print(f'== {tag}: P2 の砲台以外の攻撃（1 攻撃あたり。AI は seed 平均 / 人間は実際の 1 局）')
    cols = ['攻撃', '部隊×R', '攻撃/部隊R', '攻撃側HP', '相手HP', 'ダメージ', '価値(千)', '撃破率', '反撃', '自地形%', '相手地形%', '失った']
    print('   ' + f'{"兵種":<12}' + ''.join(f'{c:>12}' for c in cols))
    types = sorted(set(ai) | set(hu), key=lambda t: -(ai[t]['n'] + hu[t]['n']))
    for t in types:
        for label, acc, ur in (('AI', ai, ur_ai), ('人間', hu, ur_h)):
            c = acc[t]
            n = c['n'] or 1
            cells = [c['n'], ur[t], c['n'] / (ur[t] or 1), c['atk_hp'] / n, c['def_hp'] / n, c['dmg'] / n,
                     c['val'] / n, c['kill'] / n, c['counter'] / n, c['atk_def'] / (c['atk_def_n'] or 1),
                     c['def_def'] / (c['def_def_n'] or 1), acc[t]['lost']]
            print(f'   {t + " " + label:<12}' + ''.join(f'{v:>12.2f}' if isinstance(v, float) else f'{v:>12}'
                                                     for v in cells))
    print('   撃った相手の内訳（割合）')
    for t in types:
        for label, acc in (('AI', ai), ('人間', hu)):
            c = acc[t]
            n = c['n'] or 1
            vs = sorted(((k[3:], v / n) for k, v in c.items() if k.startswith('vs:')), key=lambda kv: -kv[1])
            print(f'     {t + " " + label:<14}' + '  '.join(f'{k} {v:.0%}' for k, v in vs[:6]))


for tag in sys.argv[1:]:
    report(tag)
