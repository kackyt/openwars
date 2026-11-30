"""手番後の占領と陣地の確保を、人間の再生と V4 の試験版で比べる（診断用）。

使い方: python -X utf8 capture_state.py <作業ディレクトリ> ivkBRe [--turns 14-1] [--detail]
- 所有: 手番後に P2 が所有する拠点の数
- 新規: この手番に P2 が取った拠点の数
- 占領進捗: この手番に、P2 以外の拠点で占領が進んだ量の合計（手番開始の残り − 手番後の残り）
  （拠点の「占領の残り」は占領後に戻されないので、手番後の値だけでは測れない。手番開始の盤面と比べる）
- 森 / y>=8 / y>=7: その位置にいる自軍の数（生産した部隊は生産マスにいるので含まない）
--detail で、12 seed 中の出現数が人間と違う拠点の所有・占領中、自軍の位置を出す。
"""
import json, statistics as st, sys, os, collections
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import breakthrough as b

work, variants = sys.argv[1], sys.argv[2].split(",")
turns = "14-1"; detail = "--detail" in sys.argv
if "--turns" in sys.argv:
    turns = sys.argv[sys.argv.index("--turns") + 1]
lo, hi = sorted(int(x) for x in turns.split("-")) if "-" in turns else (int(turns), int(turns))


def load(v, t, s):
    path = "human-replay" if v == "human" else f"runs/{v}"
    return json.load(open(f"{work}/{path}/t{t}-s{s}.json", encoding="utf-8"))


START = {h["turn"]: h for h in json.load(open(f"{work}/p2start.json", encoding="utf-8"))["results"][0]["strategic_history"]}


def start_props(t):
    return {(p["x"], p["y"]): (p["owner"] or 0, p["capture_points"]) for p in START[t]["properties"]}


def metrics(r):
    props = r["properties_after"]
    before = start_props(r["turn"])
    owned = sum(p[2] == 2 for p in props)
    new = sum(p[2] == 2 and before[(p[0], p[1])][0] != 2 for p in props)
    progress = sum(max(0, before[(p[0], p[1])][1] - p[3]) for p in props if p[2] != 2)
    produced = {(a["command"].split("target_x: ")[1].split(",")[0], a["command"].split("target_y: ")[1].split(",")[0])
                for a in r["actions"] if "ProduceUnit" in str(a.get("command", ""))}
    us = [u for u in r["units_after"] if u[0] == 2 and (str(u[2]), str(u[3])) not in produced]
    forest = sum(b.terrain[(u[2], u[3])] == "森" for u in us)
    return owned, new, progress, forest, sum(u[3] >= 8 for u in us), sum(u[3] >= 7 for u in us)


print("手番 版        所有   新規   占領進捗   森    y>=8  y>=7")
for t in range(hi, lo - 1, -1):
    for v in ["human"] + variants:
        rows = [metrics(load(v, t, s)) for s in range(1, 13)]
        m = [st.mean(x[i] for x in rows) for i in range(6)]
        print(f"T{t:<3} {v:8} {m[0]:6.2f} {m[1]:5.2f} {m[2]:8.1f} {m[3]:6.2f} {m[4]:5.2f} {m[5]:5.2f}")
    if detail:
        for v in variants:
            for name, key in [("拠点の変化(位置,所有者,占領の残り)", lambda r: [((p[0], p[1]), p[2], p[3]) for p in r["properties_after"] if start_props(r["turn"])[(p[0], p[1])] != (p[2], p[3])]),
                              ("自軍の位置", lambda r: [(u[2], u[3]) for u in r["units_after"] if u[0] == 2])]:
                ch = collections.Counter(x for s in range(1, 13) for x in set(key(load("human", t, s))))
                cv = collections.Counter(x for s in range(1, 13) for x in set(key(load(v, t, s))))
                diff = {k: (ch[k], cv[k]) for k in set(ch) | set(cv) if ch[k] != cv[k]}
                print(f"   {v} {name} 人間/V4（12局中）:", sorted(diff.items()))
