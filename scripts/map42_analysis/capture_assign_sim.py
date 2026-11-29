"""占領割当の決め方を、敵なしの簡易モデルで比べる試作（診断用、エンジンは使わない）。

モデル:
  - map_42 hex。P2 の工場 (3..7,3) で毎手番 T1〜T3 に歩兵 5 体を生産（人間の購入列と同じ）。
    生産された歩兵は翌手番から動ける。
  - 歩兵は移動力 3、地形コストは movement.csv の「歩兵」。敵・ZOC は無視（敵の妨害は別問題として切り離す）。
  - 拠点に着いた手番から占領を始め、1 手番に HP100 分（都市 200 → 2 手番、空港 300 → 3 手番）進む。
  - 指標: T5 開始時の P2 所有拠点数（初期 5 を含む）と、T5 までの収入合計。

方針:
  current : 今の AI の並び（前線都市を自軍首都に近い順、次に前線以外を首都から遠い順）に、最寄りの歩兵を貪欲に割当
  myopic  : 今いる歩兵だけで、完了手番の合計が最小になる割当（ハンガリー法）
  horizon : 今後 2 手番に生産される歩兵も含めて完了手番の合計を最小化し、今いる歩兵の割当だけ採用（ハンガリー法）
"""
import heapq
import sys
import os

sys.path.insert(0, os.path.dirname(__file__))
import breakthrough as b

FACTORIES = [(x, 3) for x in range(3, 8)]
CAPITAL = (5, 3)
BIG = 10**6
INCOME = {"首都": 4000, "都市": 1000, "工場": 1000, "空港": 2000}
POINTS = {"都市": 200, "工場": 200, "空港": 300, "首都": 400}


def home_targets():
    """P2 陣（y<=5）の中立拠点。"""
    return [p for p, t in b.terrain.items() if t in POINTS and p[1] <= 5 and p not in FACTORIES and p != CAPITAL]


def move_cost_field(src):
    """歩兵の移動コスト（敵なし）。"""
    cost = {src: 0}
    heap = [(0, src)]
    while heap:
        c, p = heapq.heappop(heap)
        if c > cost[p]:
            continue
        for n in b.neighbors(*p):
            tc = b.move_cost["歩兵"].get(b.terrain[n], 99)
            if tc >= 99:
                continue
            if c + tc < cost.get(n, BIG):
                cost[n] = c + tc
                heapq.heappush(heap, (c + tc, n))
    return cost


FIELDS = {}


def turns_to_reach(src, dst):
    if src not in FIELDS:
        FIELDS[src] = move_cost_field(src)
    c = FIELDS[src].get(dst, BIG)
    if c >= BIG:
        return BIG
    return max(1, -(-c // 3))  # 移動力 3 で何手番目に着くか（0 マスでも 1 手番目扱い）


def completion_turn(unit_pos, ready_turn, target, progress):
    """ready_turn に動き始めた歩兵が target の占領を終える手番。"""
    arrive = ready_turn + turns_to_reach(unit_pos, target) - 1 if unit_pos != target else ready_turn
    actions = -(-progress // 100)
    return arrive + actions - 1


def hungarian(cost):
    """正方でない行列にも対応する最小費用割当（行 <= 列）。戻り値: 行 -> 列。"""
    n, m = len(cost), len(cost[0]) if cost else 0
    if n == 0:
        return {}
    u = [0] * (n + 1)
    v = [0] * (m + 1)
    p = [0] * (m + 1)
    way = [0] * (m + 1)
    for i in range(1, n + 1):
        p[0] = i
        j0 = 0
        minv = [float("inf")] * (m + 1)
        used = [False] * (m + 1)
        while True:
            used[j0] = True
            i0, delta, j1 = p[j0], float("inf"), 0
            for j in range(1, m + 1):
                if not used[j]:
                    cur = cost[i0 - 1][j - 1] - u[i0] - v[j]
                    if cur < minv[j]:
                        minv[j], way[j] = cur, j0
                    if minv[j] < delta:
                        delta, j1 = minv[j], j
            for j in range(m + 1):
                if used[j]:
                    u[p[j]] += delta
                    v[j] -= delta
                else:
                    minv[j] -= delta
            j0 = j1
            if p[j0] == 0:
                break
        while True:
            j1 = way[j0]
            p[j0] = p[j1]
            j0 = j1
            if j0 == 0:
                break
    return {p[j] - 1: j - 1 for j in range(1, m + 1) if p[j]}


def assign(policy, turn, units, remaining, progress):
    """units: [(id, pos)] 今動ける歩兵。remaining: 未所有かつ未着手の拠点。戻り値: id -> 目標。"""
    if not units or not remaining:
        return {}
    if policy == "current":
        # 今の AI と同じ並び: 前線都市（y=5）を首都に近い順、それ以外を首都から遠い順。同点は (d_enemy, y, x)
        def key(t):
            front = t[1] == 5 and b.terrain[t] == "都市"
            d = b.dist(CAPITAL, t)
            return (not front, d if front else -d, t[1], t[0])
        out, free = {}, list(units)
        for t in sorted(remaining, key=key):
            if not free:
                break
            best = min(free, key=lambda u: (turns_to_reach(u[1], t), u[0]))
            out[best[0]] = t
            free.remove(best)
        return out
    rows = list(units)
    if policy == "horizon":
        # 今後 2 手番に工場で生まれる歩兵（翌手番から動ける）も仮の行として加える
        for k in (1, 2):
            if turn + k <= 4:
                rows += [(f"future{k}_{f}", f, turn + k) for f in FACTORIES]
    targets = list(remaining)
    cost = []
    for r in rows:
        ready = r[2] if len(r) > 2 else turn
        cost.append([completion_turn(r[1], ready, t, progress[t]) for t in targets])
    # 行が列より多いときは「割当なし」の列を足す
    while len(cost[0]) < len(rows):
        for row in cost:
            row.append(BIG // 10)
        targets.append(None)
    match = hungarian(cost)
    return {rows[i][0]: targets[j] for i, j in match.items() if i < len(units) and targets[j] is not None}


def simulate(policy, horizon_turn=5):
    owned = {p for p, t in b.terrain.items() if t in POINTS and p[1] <= 3 and (p in FACTORIES or p == CAPITAL)}
    progress = {p: POINTS[b.terrain[p]] for p in home_targets()}
    units = {}  # id -> {"pos", "ready", "target"}
    nid = 0
    income_total = 0
    for turn in range(1, horizon_turn):
        if turn >= 2:
            income_total += sum(INCOME[b.terrain[p]] for p in owned)
        # 動ける歩兵（占領中の歩兵はその拠点に固定）
        free = [(i, u["pos"]) for i, u in units.items() if u["target"] is None]
        taken = {u["target"] for u in units.values() if u["target"] is not None}
        remaining = [p for p in progress if p not in owned and p not in taken]
        for i, t in assign(policy, turn, free, remaining, progress).items():
            units[i]["target"] = t
        # 移動・占領
        for i, u in units.items():
            t = u["target"]
            if t is None:
                continue
            if u["pos"] != t:
                if turns_to_reach(u["pos"], t) == 1:
                    u["pos"] = t
                else:
                    # 1 手番で届かないときは、届く範囲で目標に最も近いマスへ
                    field = move_cost_field(u["pos"])
                    reach = [q for q, c in field.items() if c <= 3]
                    u["pos"] = min(reach, key=lambda q: (turns_to_reach(q, t), b.dist(q, t)))
                    continue
            progress[t] -= 100
            if progress[t] <= 0:
                owned.add(t)
                u["target"] = None
        # 生産（T1〜T3、工場が空いていれば）
        if turn <= 3:
            occupied = {u["pos"] for u in units.values()}
            for f in FACTORIES:
                if f not in occupied:
                    units[nid] = {"pos": f, "target": None}
                    nid += 1
    return len(owned), income_total, sorted(owned - set(FACTORIES) - {CAPITAL})


if __name__ == "__main__":
    for policy in ("current", "myopic", "horizon"):
        n, inc, got = simulate(policy)
        print(f"{policy:8s}: T5開始の所有拠点 {n}  T2〜T4 の収入合計 {inc}  取った拠点 {got}")
