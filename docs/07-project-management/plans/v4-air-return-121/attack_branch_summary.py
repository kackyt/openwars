"""「撃つ」と「撃たずに帰す」の分岐比較の集計（attack-branch-probe.patch の air_branch の出力を使う）。

使い方:
  python -X utf8 attack_branch_summary.py                 attack-branch.csv を集計する
  python -X utf8 attack_branch_summary.py --build <DIR>   DIR/*.jsonl から attack-branch.csv を作り直す
差はすべて「撃つ − 帰す」。区間は対局ごとに引き直した95%区間。
"""
import csv
import glob
import json
import os
import random
import statistics as st
import sys
from collections import Counter, defaultdict

CSV = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'attack-branch.csv')
H = (1, 2, 4, 8)
# 攻撃で増える「機体を失う確率」。left は撃った後に待てる手番数で、None は帰れなくなる攻撃。
CRASH = {None: .70, 0: .25, 1: .15}      # 設定5（燃料切れだけ）
LOSS = {None: .60, 0: .50, 1: .50}       # 燃料切れ＋撃墜。seed 1〜3 の記録から決めて固定
WORK = .63                               # 機体が今後与える損害 ÷ 残る価値。同上
FORMULAS = {
    '得だけ（与−反撃）': lambda c: c['dealt'] - c['counter'],
    '設定5の式': lambda c: c['dealt'] - c['counter'] - CRASH[c['left']] * c['value'],
    '直した式': lambda c: c['dealt'] - c['counter'] - LOSS[c['left']] * .37 * c['value'],
    '敵兵力の式': lambda c: c['dealt'] - WORK * (c['counter'] + LOSS[c['left']] * c['value']),
}


def build(root):
    """分岐1本を1行にする。敵の兵力などは、分岐した側の手番開始時の値。"""
    rows = []
    for path in sorted(glob.glob(f'{root}/*.jsonl')):
        for line in open(path, encoding='utf8'):
            r = json.loads(line)
            if r.get('main') or r['info']['arm'] == 'check':
                continue
            i, log = r['info'], r['log']
            me, foe = i['player'], 3 - i['player']
            state = lambda v, p, f, _: (v[foe], v[me], v[me] + f[me - 1] - v[foe] - f[foe - 1], p[me] - p[foe])
            at = {t - i['turn']: state(*x) for t, p, x in r['snaps'] if p == me}
            end = state(*r['snaps'][-1][2])  # 途中で終わった対局は最後の値を使う
            own = [x for x in log if x[2] == '攻撃' or (x[2] == '撃墜' and x[1] == me)]
            hit = [x for x in log if x[1] != me and x[2] in ('被弾', '撃墜')]
            first = [x for x in log if x[0] == i['turn'] and x[1] == me] if i['arm'] == 'attack' else []
            row = dict(game=os.path.basename(path)[:-6], case=i['case'], turn=i['turn'], type=i['type'],
                       left='' if i['left'] is None else i['left'], value=i['cost'] * max(0, i['hp'] - i['counter_hp']) / 100,
                       target=i['target'], dealt=i['dealt'], counter=i['counter'], arm=i['arm'], seed=i['seed'],
                       fate=next((x[2] for x in log if x[2] in ('給油', '撃墜', '燃料切れ')), 'なし'),
                       lost=int(any(x[2] in ('撃墜', '燃料切れ') for x in log)),
                       earn=sum(x[3] for x in own + hit), first=first[0][3] if first else 0,
                       first_net=first[0][3] - first[0][4] if first else 0)
            for h in H:
                row.update(zip((f'enemy{h}', f'own{h}', f'net{h}', f'props{h}'), at.get(h, end)))
            rows.append(row)
    with open(CSV, 'w', encoding='utf8', newline='') as f:
        w = csv.DictWriter(f, rows[0], lineterminator='\n')
        w.writeheader()
        w.writerows(rows)


def load():
    """場面ごとに、同じ乱数の「撃つ」「帰す」を組にする。"""
    text = {'game', 'case', 'type', 'target', 'arm', 'fate', 'left'}
    cases = {}
    for r in csv.DictReader(open(CSV, encoding='utf8')):
        r = {k: v if k in text else float(v) for k, v in r.items()}
        r['left'] = int(r['left']) if r['left'] else None
        c = cases.setdefault((r['game'], r['case']), {k: r[k] for k in ('game', 'turn', 'left', 'value', 'dealt', 'counter')})
        c.setdefault('arms', defaultdict(dict))[r['seed']][r['arm']] = r
    for c in cases.values():
        c['pairs'] = [a for a in c['arms'].values() if len(a) == 2]
    return [c for c in cases.values() if c['pairs']]


mean = lambda x: sum(x) / max(1, len(x))
diff = lambda c, key: mean([a['attack'][key] - a['home'][key] for a in c['pairs']])
fewer = lambda c, h=8: -diff(c, f'enemy{h}')   # 主な物差し：撃った方が、敵の兵力がどれだけ多く減ったか
work = lambda c: diff(c, 'earn')               # その機体が8手番で敵に与えた損害の差（最初の一撃を含む）


def ci(cases, f, n=1000):
    games = defaultdict(list)
    for c in cases:
        games[c['game']].append(c)
    names, r = list(games), random.Random(1)
    b = sorted(f(sum((games[g] for g in r.choices(names, k=len(names))), [])) for _ in range(n))
    return f(cases), b[int(n * .025)], b[int(n * .975)]


def show(cases, f, fmt='+,.0f'):
    if not cases:
        return '-'
    m, l, h = ci(cases, lambda z: mean([f(c) for c in z]))
    return f'{m:{fmt}} [{l:{fmt}}〜{h:{fmt}}]'


def main():
    cs = load()
    groups = [(f'余裕{l}', [c for c in cs if c['left'] == l]) for l in (None, 0, 1)]
    print(f"局{len({c['game'] for c in cs})} 場面{len(cs)} 組{sum(len(c['pairs']) for c in cs)}（余裕None＝撃つと帰れなくなる）")
    print('\n1. 物差しごとの差')
    for name, key, sign, fmt in (('敵の兵力の減り（主）', 'enemy', -1, '+,.0f'), ('自軍の兵力', 'own', 1, '+,.0f'),
                                 ('純資産差', 'net', 1, '+,.0f'), ('拠点差', 'props', 1, '+.2f')):
        print(f'  {name}', ' | '.join(f"{h}手番後 {show(cs, lambda c, h=h: sign * diff(c, f'{key}{h}'), fmt)}" for h in H))
    print('\n2. 式の判断と、8手番後の敵の兵力の減り')
    print('  いつも撃つ', show(cs, fewer))
    for name, f in FORMULAS.items():
        yes, no = [c for c in cs if f(c) > 0], [c for c in cs if f(c) <= 0]
        print(f"  {name}: 撃つ{len(yes)}件 {show(yes, fewer)} | 帰す{len(no)}件 {show(no, fewer)} | 従う利益 "
              f"{show(cs, lambda c: fewer(c) if f(c) > 0 else 0)} | 相関{st.correlation([f(c) for c in cs], [fewer(c) for c in cs]):.2f}")
    print('\n3. 同じ場面で乱数だけ替えた2回の相関')
    two = [list(c['arms'].values()) for c in cs if len(c['pairs']) == 2]
    for h in H:
        print(f"  敵の兵力 {h}手番後 {st.correlation(*zip(*[[a['attack'][f'enemy{h}'] - a['home'][f'enemy{h}'] for a in p] for p in two])):+.2f}")
    print('\n4. 式の部品')
    for name, q in groups:
        left = q[0]['left']
        arm = lambda a, k: mean([mean([p[a][k] for p in c['pairs']]) for c in q])
        gone = lambda c: mean([(p['attack']['fate'] in ('撃墜', '燃料切れ')) - (p['home']['fate'] in ('撃墜', '燃料切れ')) for p in c['pairs']])
        later = lambda c: mean([p['home']['earn'] - p['attack']['earn'] + p['attack']['first'] for p in c['pairs']])
        print(f"  {name} n{len(q)}: 最初の一撃の差引 予測{mean([c['dealt'] - c['counter'] for c in q]):,.0f} 実際{arm('attack', 'first_net'):,.0f}"
              f" | 給油までに失う確率の増え方 式{LOSS[left]:.0%} 実際{show(q, gone, '+.0%')} | 帰した機体の働き÷残る価値 {arm('home', 'earn') / mean([c['value'] for c in q]):.2f}"
              f" | 後の働きの減り 式{WORK * mean([c['counter'] + LOSS[left] * c['value'] for c in q]):,.0f} 実際{show(q, later)}")
        for a, label in (('attack', '撃つ'), ('home', '帰す')):
            fate = Counter(p[a]['fate'] for c in q for p in c['pairs'])
            print(f"    {label}: 最初の結末 {({k: f'{v / sum(fate.values()):.0%}' for k, v in fate.most_common()})} 8手番以内に失う{arm(a, 'lost'):.0%} 与えた損害{arm(a, 'earn'):,.0f}")
    print('\n5. その機体が与えた損害だけで見た場合（結果を見た後の追加分析）')
    rules = {**FORMULAS, '帰れなくなる時だけ帰す': lambda c: -1 if c['left'] is None else 1}
    for name, f in rules.items():
        print(f"  {name}: いつも撃つとの差 {show(cs, lambda c: 0 if f(c) > 0 else -work(c))}")
    f, g = FORMULAS['敵兵力の式'], rules['帰れなくなる時だけ帰す']
    print('  敵兵力の式 − 帰れなくなる時だけ帰す', show(cs, lambda c: work(c) * ((f(c) > 0) - (g(c) > 0))))
    print('\n6. 与える損害の見込み別')
    for name, q in (('帰れなくなる', groups[0][1]), ('余裕0〜1', groups[1][1] + groups[2][1])):
        for low, high in ((0, 2000), (2000, 5000), (5000, 10000), (10000, 10**9)):
            z = [c for c in q if low <= c['dealt'] < high]
            print(f'  {name} {low:,}以上 n{len(z)}: 機体の働き {show(z, work)} | 敵の兵力の減り {show(z, fewer)}')


if __name__ == '__main__':
    if sys.argv[1:2] == ['--build']:
        build(sys.argv[2])
    else:
        main()
