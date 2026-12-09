"""分岐（branch_foot_plan.py）の窓の間の、砲台以外の部隊の働きと戦況を、人間ログの同じラウンドと比べる。

使い方（リポジトリ直下から。分岐は攻撃を記録する branch_sim で回したもの）:

    python3 scripts/artillery_destination/branch_other_units.py noold

窓: branch_gun_contribution.py と同じ（積んだ次のラウンド F から、人間が降ろした 3 ラウンド後か R34 まで）。
数えるもの（P2 = 人間／AI の側）:
- 砲台以外の攻撃: 回数、与えたダメージの価値（HP/100 × 生産コスト）、撃破数
- 受けた攻撃（P1 から P2 へ）: 受けたダメージの価値、失った部隊数
- 窓の終わりの盤面: P1・P2 の残りの戦力（生産コスト × HP/100 の合計）、P2 の拠点数
- 窓の間の生産額（P2）
兵種ごとの内訳（砲台以外の攻撃）も出す。

人間は実際の 1 局、AI は 4 seed の平均。窓が重なる運搬があるので、合計は重複して数えている。
"""
import collections
import glob
import json
import sys

sys.path.insert(0, 'scripts/artillery_destination')
from branch_gun_contribution import COST, EXTRA, H, HUMAN_JSONL, JA, TRIPS, value  # noqa: E402

EN = {ja: en for en, ja in JA.items()}


def human_events():
    """人間ログの最後の対局のイベント（対局のやり直しでラウンドが戻る所で区切る）。"""
    events = [json.loads(line) for line in open(HUMAN_JSONL, encoding='utf8')]
    start = 0
    for i in range(1, len(events)):
        if events[i]['turn'] < events[i - 1]['turn']:
            start = i
    return events[start:]


def human_rows():
    """人間ログの攻撃（ラウンド, 手番の側, 攻撃側兵種, 防御側兵種, ダメージ, 撃破）と生産（ラウンド, 側, 兵種）。"""
    alive = {}
    attacks, produced = [], []
    for e in human_events():
        if e['event'] == 'UnitProduced':
            alive[e['entity']] = e['unit_type']
            produced.append((e['turn'], e['player'], e['unit_type']))
        if e['event'] == 'UnitAttacked':
            attacks.append((e['turn'], e['player'], alive.get(e['attacker'], '?'), alive.get(e['defender'], '?'),
                            e['damage_dealt'], e['defender_hp_after'] == 0))
    return attacks, produced


def force(units, player):
    """その側の残りの戦力（生産コスト × HP/100 の合計、千単位）。"""
    return sum(u.get('cost', COST.get(u['unit_type'], 0)) * u['hp'] / 100
               for u in units if u['player_id'] == player) / 1000


def window_stats(attacks, lo, hi):
    """窓 [lo, hi] の、P2 の砲台以外の攻撃と、P2 が受けた攻撃。"""
    g = collections.Counter()
    by_type = collections.defaultdict(collections.Counter)
    for rnd, player, atype, dtype, dmg, kill in attacks:
        if not lo <= rnd <= hi:
            continue
        if player == 2 and atype != 'Artillery':
            g['shots'] += 1
            g['dealt'] += value(dtype, dmg) / 1000
            g['kills'] += kill
            by_type[atype]['shots'] += 1
            by_type[atype]['dealt'] += value(dtype, dmg) / 1000
            by_type[atype]['kills'] += kill
        if player == 1:
            g['taken'] += value(dtype, dmg) / 1000
            g['lost'] += kill
            # 受けた側（P2）の兵種ごとの内訳は、キーの頭に「-」を付けて分ける
            by_type['-' + dtype]['taken'] += value(dtype, dmg) / 1000
            by_type['-' + dtype]['lost'] += kill
    return g, by_type


KEYS = [('shots', '攻撃'), ('dealt', '与価値(千)'), ('kills', '撃破'), ('taken', '受価値(千)'), ('lost', '失った'),
        ('p1_left', 'P1残(千)'), ('p2_left', 'P2残(千)'), ('props', 'P2拠点'), ('built', 'P2生産(千)')]

H_ATTACKS, H_PRODUCED = human_rows()
for tag in sys.argv[1:]:
    tot_ai, tot_h = collections.Counter(), collections.Counter()
    type_ai, type_h = collections.defaultdict(collections.Counter), collections.defaultdict(collections.Counter)
    print(f'== {tag}（AI は seed 平均、人間は実際の 1 局）')
    print(f'   {"運搬":<14}{"窓":<9}' + ''.join(f'{label + " AI/人間":>17}' for _, label in KEYS))
    for gun, F, dr, _ in TRIPS:
        hi = min(dr + EXTRA, 34)
        ai = collections.Counter()
        ai_types = collections.defaultdict(collections.Counter)
        n = 0
        for path in sorted(glob.glob(f'.tmp/art20/{tag}_s*/g{gun}_f{F}/seed0.json')):
            res = json.load(open(path))['results'][0]
            if 'attacks' not in res:
                continue
            hist = {s['turn']: s for s in res['strategic_history']}
            rows = [(a['round'], a['player'], a['attacker_type'], a['defender_type'], a['damage_dealt'],
                     a['defender_hp_after'] == 0) for a in res['attacks']]
            g, by_type = window_stats(rows, F, hi)
            end = hist[max(t for t in hist if t <= hi)]
            g['p1_left'] = force(end['units'], 1)
            g['p2_left'] = force(end['units'], 2)
            g['props'] = sum(1 for p in end['properties'] if p['owner'] == 2)
            # 窓の間に現れた P2 の部隊（開始の盤面に無い ID）を生産とみなす
            start_ids = {u['unit_id'] for u in res['strategic_history'][0]['units']}
            new = {}
            for t in sorted(hist):
                if F <= t <= hi:
                    for u in hist[t]['units']:
                        if u['player_id'] == 2 and u['unit_id'] not in start_ids:
                            new.setdefault(u['unit_id'], u['cost'])
            g['built'] = sum(new.values()) / 1000
            ai += g
            for atype, c in by_type.items():
                ai_types[atype] += c
            n += 1
        if n == 0:
            continue
        for atype, c in ai_types.items():
            type_ai[atype].update({k: v / n for k, v in c.items()})
        h, by_type = window_stats(H_ATTACKS, F, hi)
        end = H[max(t for t in H if t <= hi)]
        h['p1_left'] = force(end['units'], 1)
        h['p2_left'] = force(end['units'], 2)
        h['props'] = sum(1 for p in end['properties'] if p['owner'] == 2)
        h['built'] = sum(COST.get(JA.get(t, ''), 0) for r, p, t in H_PRODUCED if p == 2 and F <= r <= hi) / 1000
        for atype, c in by_type.items():
            type_h[atype].update(c)
        tot_h += h
        for k, _ in KEYS:
            tot_ai[k] += ai[k] / n
        print(f'   gun{gun} R{F}〜{dr:<5}R{F}-{hi:<5}'
              + ''.join(f'{ai[k] / n:>9.1f}/{h[k]:<7.1f}' for k, _ in KEYS))
    print(f'   {"合計":<23}' + ''.join(f'{tot_ai[k]:>9.1f}/{tot_h[k]:<7.1f}' for k, _ in KEYS))
    print('   注: 窓が重なる運搬があるので、合計は重複して数えている。残り・拠点は窓の終わりの値の合計')
    print('   兵種ごと（砲台以外の攻撃、全運搬の窓の合計）: 攻撃 / 与価値(千) / 撃破  AI → 人間')
    attackers = [t for t in set(type_ai) | set(type_h) if not t.startswith('-')]
    for atype in sorted(attackers, key=lambda t: -type_h[t]['dealt'] - type_ai[t]['dealt']):
        a, b = type_ai[atype], type_h[atype]
        print(f'     {atype:<12} {a["shots"]:>6.1f} / {a["dealt"]:>6.1f} / {a["kills"]:>5.1f}  →  '
              f'{b["shots"]:>4} / {b["dealt"]:>6.1f} / {b["kills"]:>3}')
    print('   兵種ごと（P2 が受けた攻撃、全運搬の窓の合計）: 受価値(千) / 失った  AI → 人間')
    defenders = [t for t in set(type_ai) | set(type_h) if t.startswith('-')]
    for dtype in sorted(defenders, key=lambda t: -type_h[t]['taken'] - type_ai[t]['taken']):
        a, b = type_ai[dtype], type_h[dtype]
        print(f'     {dtype[1:]:<12} {a["taken"]:>6.1f} / {a["lost"]:>5.1f}  →  {b["taken"]:>6.1f} / {b["lost"]:>3}')
