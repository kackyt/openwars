"""T4 開始盤面で「占領（完了・開始）を減らさずに、森の陣地線へ何体入れられるか」を調べる（診断用）。

1 手番の割当を、辞書式に (完了数, 陣地線のマス数, 開始数) を最大化するハンガリー法で解く。
到達マスは engine と同じ規則（ZOC 停止・敵マス通過不可）の breakthrough.reachable を使う。
陣地線のマスは y=7 の森（自陣から見て最初の森の列）。座標の決め打ちは、この診断の比較対象に限る。
"""
import json, sys, os
sys.path.insert(0, os.path.dirname(__file__))
import breakthrough as b
from capture_assign_sim import hungarian


def solve(start, props, line_cells, weights):
    occ = {(u["x"], u["y"]): u for u in start}
    own = [u for u in start if u["player_id"] == 2 and u["unit_type"] in ("軽歩兵", "重歩兵")]
    jobs = []
    for q, p in props.items():
        if p["owner"] == 2 or q in occ and occ[q]["player_id"] == 1:
            continue
        jobs.append(("cap", q, p["capture_points"]))
    jobs += [("line", q, 0) for q in line_cells if q not in occ or occ[q]["player_id"] == 2]
    cost = []
    for u in own:
        reach = b.reachable(u, occ)
        power = ((u["hp"] + 9) // 10) * 10
        row = []
        for kind, q, pts in jobs:
            here = (u["x"], u["y"]) == q
            ok = here or (q in reach and (q not in occ or occ[q]["unit_id"] == u["unit_id"]))
            if not ok:
                row.append(0); continue
            if kind == "cap":
                row.append(-(weights["complete"] if pts <= power else weights["start"] if pts <= 200 else weights["start_slow"]))
            else:
                row.append(-weights["line"])
        cost.append(row)
    while len(cost[0]) < len(cost):
        for r in cost: r.append(0)
    m = hungarian(cost)
    res = {"complete": 0, "start": 0, "start_slow": 0, "line": 0}
    for i, j in m.items():
        if j < len(jobs) and cost[i][j] < 0:
            kind, q, pts = jobs[j]
            u = own[i]
            if kind == "line": res["line"] += 1
            else:
                power = ((u["hp"] + 9) // 10) * 10
                res["complete" if pts <= power else "start" if pts <= 200 else "start_slow"] += 1
    return res, len(own)


if __name__ == "__main__":
    import glob
    n = len(b.units_md)
    W = {"complete": 10**6, "line": 10**3, "start": 10, "start_slow": 1}  # 辞書式: 完了 > 陣地線 > 都市の開始 > 空港の開始
    line = [(x, 7) for x in range(1, 10) if b.terrain[(x, 7)] == "森"]
    for f in sorted(glob.glob(sys.argv[1] + "/seed*.json"), key=lambda s: int(s.split("seed")[-1][:-5]))[:4]:
        g = json.load(open(f))["results"][0]
        ah = {(a["round"], a["player_id"]): a for a in g["action_history"]}
        for t in (4, 5):
            a = ah[(t, 2)]
            props = {(p["x"], p["y"]): p for p in a["start_properties"]}
            res, k = solve(a["start_units"], props, line, W)
            W2 = dict(W, line=0)
            res0, _ = solve(a["start_units"], props, line, W2)
            print(os.path.basename(f), f"T{t} 歩兵{k}体: 陣地線を入れた割当 {res} / 占領だけの割当 {res0}")
