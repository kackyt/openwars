"""敵（P1）の手番開始時に、自軍（P2）の部隊が敵首都の近くに何体いたかを、人間戦と V4 の対局で比べる。

V200 は自軍首都から restricted_radius（map_42 は 2）以内に敵がいると制限モードに入り、生産の兵種選びと
部隊の行動順が変わる（engine/src/ai/v100/action.rs の select_restricted_mode_target）。
使い方: python3 capital_pressure.py <人間ログ.jsonl> <対局ディレクトリ>...
"""
import glob
import json
import sys


def cube(x, y):
    # odd-r のオフセット座標をキューブ座標へ（engine/src/resources/grid.rs と同じ）
    q = x - (y - (y & 1)) // 2
    return q, y, -q - y


def dist(a, b):
    a, b = cube(*a), cube(*b)
    return sum(abs(i - j) for i, j in zip(a, b)) // 2


def near(units, cap):
    # 首都からの距離 2 以内 / 3 以内 の P2 部隊数
    d = [dist((u[0], u[1]), cap) for u in units]
    return sum(x <= 2 for x in d), sum(x <= 3 for x in d)


def main():
    hl, dirs = sys.argv[1], sys.argv[2:]
    cap = (5, 11)
    h = {}
    for l in open(hl):
        e = json.loads(l)
        if e["event"] == "TurnSnapshot" and e["player"] == 1:
            h[e["turn"]] = near([(u["x"], u["y"]) for u in e["units"] if u["player"] == 2], cap)
    stats = []
    for d in dirs:
        per = []
        for f in sorted(glob.glob(f"{d}/**/seed*.json", recursive=True)):
            g = json.load(open(f))["results"][0]
            per.append({
                e["turn"]: near([(u["x"], u["y"]) for u in e["start_units"] if u["player_id"] == 2], cap)
                for e in g["action_history"] if e["player_id"] == 1
            })
        stats.append(per)
    print("turn | human(≤2,≤3) | " + " | ".join(f"{d.split('/')[-1]}: ≤2平均 ≤2が1体以上の局 ≤3平均" for d in dirs))
    for t in range(6, 15):
        row = f"T{t:2} | {h.get(t)}"
        for per in stats:
            v = [p.get(t, (0, 0)) for p in per]
            n = len(v)
            row += f" | {sum(x[0] for x in v)/n:.2f} {sum(x[0] > 0 for x in v)}/{n} {sum(x[1] for x in v)/n:.2f}"
        print(row)


main()
