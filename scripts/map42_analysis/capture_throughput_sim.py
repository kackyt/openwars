"""「毎手番、届く拠点で占領を進める歩兵を最大にする」割当で T5 に何拠点取れるか（敵なしの試算）。

割当は 1 手番ごとの最大重み対応づけ（ハンガリー法）。重みは辞書式で
  1) この手番に占領が完了する数（残り耐久 <= 占領力）
  2) 占領を進めた回数
の順に大きいほどよい。拠点の残り耐久は拠点に残り、別の歩兵が続きを進められる（エンジンと人間ログで確認済み）。
同点の崩し方による偶然を除くため、歩兵と拠点の並び順を変えて何通りか回す。
"""
import random, sys, os
sys.path.insert(0, os.path.dirname(__file__))
import breakthrough as b
from capture_assign_sim import FACTORIES, CAPITAL, POINTS, home_targets, move_cost_field, hungarian


def run(seed):
    rnd = random.Random(seed)
    owned = {p for p in FACTORIES} | {CAPITAL}
    remaining = {p: POINTS[b.terrain[p]] for p in home_targets()}
    units = []  # [pos]
    for turn in range(1, 5):
        # 占領に使える歩兵（今の位置から 1 手番で届く、空いている拠点）
        order = list(range(len(units)))
        rnd.shuffle(order)
        props = [p for p in remaining if p not in owned]
        rnd.shuffle(props)
        if order and props:
            n = len(units)
            big = n + 1  # 完了 1 件は「進めた回数」全部より重い（辞書式）
            cost = []
            for i in order:
                field = move_cost_field(units[i])
                row = []
                for p in props:
                    others = {units[k] for k in range(len(units)) if k != i}
                    if field.get(p, 99) <= 3 and p not in others:
                        w = 1 + (big if remaining[p] <= 100 else 0)
                        row.append(-w)
                    else:
                        row.append(0)
                cost.append(row)
            while len(cost[0]) < len(cost):
                for r in cost:
                    r.append(0)
            match = hungarian(cost)
            for r, c in match.items():
                if c < len(props) and cost[r][c] < 0:
                    i, p = order[r], props[c]
                    units[i] = p
                    remaining[p] -= 100
                    if remaining[p] <= 0:
                        owned.add(p)
        # 割り当てられなかった歩兵が工場上にいれば、生産のために工場を空ける（届く空きマスへ）
        occupied = set(units)
        for i, u in enumerate(units):
            if u in FACTORIES:
                field = move_cost_field(u)
                free = [q for q, c in field.items() if 0 < c <= 3 and q not in occupied and q not in FACTORIES and q != CAPITAL]
                if free:
                    q = min(free, key=lambda q: (q[1] if q[1] > 3 else 9, q))
                    occupied.discard(u); occupied.add(q); units[i] = q
        if turn <= 3:
            for f in FACTORIES:
                if f not in set(units):
                    units.append(f)
    return len(owned)


if __name__ == "__main__":
    results = [run(s) for s in range(50)]
    from collections import Counter
    print("T5 開始時の所有拠点（並び順を変えた 50 通り）:", dict(Counter(results)))
