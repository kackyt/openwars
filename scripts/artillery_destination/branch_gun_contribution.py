"""分岐（branch_foot_plan.py）で運んだ砲台の戦力の貢献を、人間ログの同じ砲台・同じラウンドと比べる。

使い方（リポジトリ直下から。分岐は攻撃を記録する branch_sim で回したもの）:

    python3 scripts/artillery_destination/branch_gun_contribution.py off now

窓: 分岐の開始ラウンド F（積んだ次のラウンド）から分岐の最後のラウンド（人間が降ろした 3 ラウンド後か R34）まで。
数えるもの（P2 の攻撃だけ）:
- 運んだ砲台: 射撃数、中戦車・重自走砲への射撃数、与えたダメージ（HP）、与えたダメージの価値（HP/100 × 生産コスト）、撃破数
- P2 の砲台すべての中戦車・重自走砲への射撃数（運んだ砲台の置き場が、ほかの砲台の射撃をふさいでいないかも見る）

人間は実際の 1 局（乱数は 1 通り）。AI は 4 seed の平均。人間の命令を seed だけ替えて再生した値ではないので、
撃破数とダメージは乱数の分だけ幅がある（射撃数は乱数の影響が小さい）。
"""
import collections
import glob
import json
import os
import sys

sys.path.insert(0, 'scripts/artillery_destination')
# branch_foot_plan.py と同じ運搬の一覧（砲台, 分岐開始ラウンド F, 人間が降ろしたラウンド, 人間の降ろし先）と EXTRA
TRIPS = [(56,3,4,(10,18)),(69,4,5,(11,18)),(76,5,15,(2,17)),(95,7,10,(6,17)),(63,10,17,(5,14)),
         (69,13,16,(4,14)),(95,20,23,(6,12)),(76,21,21,(5,13)),(69,23,24,(5,9)),(56,24,27,(8,8)),
         (63,26,26,(7,10)),(95,28,28,(8,7)),(76,28,30,(9,6)),(69,30,30,(7,7)),(63,31,33,(11,7))]
EXTRA = 3

HEAVY = {'MdTank', 'HeavySpGun'}
HUMAN_JSONL = 'scripts/artillery_destination/data/battle_map20_v200_vs_human.jsonl'
H = {s['turn']: s for s in json.load(open('.tmp/art20/logs/seed0.json'))['results'][0]['strategic_history']}

# 兵種（英語名）→ 生産コスト
JA = {'Infantry': '軽歩兵', 'Mech': '重歩兵', 'Recon': '装甲車', 'Tank': '軽戦車', 'MdTank': '中戦車', 'TankZ': '重戦車',
      'Artillery': '砲台', 'LightSpGun': '軽自走砲', 'HeavySpGun': '重自走砲', 'Rockets': 'ロケットランチャー',
      'AntiAir': '対空戦車', 'Missiles': '対空ミサイル', 'SupplyTruck': '補給輸送車'}
COST = {}
for line in open('engine/src/resources/master_data/unit.csv', encoding='utf8').read().splitlines()[1:]:
    f = line.split(',')
    COST[f[0]] = int(f[1])


def value(defender_type, damage):
    return damage / 100 * COST.get(JA.get(defender_type, ''), 0)


def human_attacks():
    """人間ログの最後の対局の P2 の攻撃（ラウンド, 攻撃側ID, 攻撃側兵種, 防御側兵種, ダメージ, 撃破）。"""
    events = [json.loads(l) for l in open(HUMAN_JSONL, encoding='utf8')]
    # 対局のやり直しでラウンドが戻る所で区切り、最後の対局だけ使う
    start = 0
    for i in range(1, len(events)):
        if events[i]['turn'] < events[i - 1]['turn']:
            start = i
    alive = {}
    out = []
    for e in events[start:]:
        if e['event'] == 'UnitProduced':
            alive[e['entity']] = e['unit_type']
        if e['event'] == 'UnitAttacked' and e['player'] == 2:
            out.append((e['turn'], e['attacker'], alive.get(e['attacker'], '?'), alive.get(e['defender'], '?'),
                        e['damage_dealt'], e['defender_hp_after'] == 0))
    return out


def stats(rows, gun, lo, hi):
    """窓 [lo, hi] の、運んだ砲台の成績と、P2 の砲台すべての中戦車・重自走砲への射撃数。"""
    g = collections.Counter()
    for rnd, attacker, atype, dtype, dmg, kill in rows:
        if not lo <= rnd <= hi or atype != 'Artillery':
            continue
        if dtype in HEAVY:
            g['all_heavy'] += 1
        if attacker != gun:
            continue
        g['shots'] += 1
        g['heavy'] += dtype in HEAVY
        g['damage'] += dmg
        g['value'] += value(dtype, dmg)
        g['kills'] += kill
    return g


def gun_in_branch(start_units, gun, F):
    """分岐の開始盤面で、人間の盤面の輸送車と同じ位置の輸送車に積まれた砲台の ID。"""
    hu = {u['unit_id']: u for u in H[F - 1]['units']}
    truck = hu[gun]['transporting_by']
    tpos = (hu[truck]['x'], hu[truck]['y'])
    byid = {u['unit_id']: u for u in start_units}
    cands = [u for u in start_units if u['player_id'] == 2 and u['unit_type'] == '砲台' and u['transporting_by']
             and (byid[u['transporting_by']]['x'], byid[u['transporting_by']]['y']) == tpos]
    return cands[0]['unit_id']


def main():
    human = human_attacks()
    KEYS = ['shots', 'heavy', 'damage', 'value', 'kills', 'all_heavy']
    for tag in sys.argv[1:]:
        tot_ai = collections.Counter(); tot_h = collections.Counter(); n_seeds = set()
        print(f'== {tag}（AI は seed 平均、人間は実際の 1 局）')
        print(f'   {"運搬":<14}{"窓":<9}' + ''.join(f'{k:>18}' for k in
              ['射撃 AI/人間', '中重 AI/人間', 'ダメージ AI/人間', '価値(千) AI/人間', '撃破 AI/人間', '全砲台の中重 AI/人間']))
        for gun, F, dr, hdrop in TRIPS:
            hi = min(dr + EXTRA, 34)
            ai = collections.Counter(); n = 0
            for path in sorted(glob.glob(f'.tmp/art20/{tag}_s*/g{gun}_f{F}/seed0.json')):
                res = json.load(open(path))['results'][0]
                if 'attacks' not in res:
                    continue
                g = gun_in_branch(res['strategic_history'][0]['units'], gun, F)
                rows = [(a['round'], a['attacker'], a['attacker_type'], a['defender_type'], a['damage_dealt'],
                         a['defender_hp_after'] == 0) for a in res['attacks'] if a['player'] == 2]
                ai += stats(rows, g, F, hi); n += 1
                n_seeds.add(path.split('/')[2])
            if n == 0:
                continue
            h = stats(human, gun, F, hi)
            tot_h += h
            for k in KEYS:
                tot_ai[k] += ai[k] / n
            cells = ''.join(f'{ai[k] / n / (1000 if k == "value" else 1):>9.1f}/{h[k] / (1000 if k == "value" else 1):<8.1f}'
                            for k in KEYS)
            print(f'   gun{gun} R{F}〜{dr:<5}R{F}-{hi:<5}' + cells)
        print(f'   {"合計":<23}' + ''.join(
            f'{tot_ai[k] / (1000 if k == "value" else 1):>9.1f}/{tot_h[k] / (1000 if k == "value" else 1):<8.1f}' for k in KEYS))
        print('   注: 窓が重なる運搬（同じラウンドに複数の砲台を運ぶ）があるので、全砲台の中重の合計は重複して数えている')


if __name__ == '__main__':
    main()
