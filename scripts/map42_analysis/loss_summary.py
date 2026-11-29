"""T5 の拠点、T5〜T9 の損耗、y 分布、T11/T14 の敵残存、思考時間をまとめる（診断用）。"""
import json, glob, sys, collections, statistics as st, os
sys.path.insert(0, os.path.dirname(__file__))
import breakthrough as b
root = sys.argv[1]
rows = []
for f in sorted(glob.glob(root + "/seed*.json"), key=lambda s: int(s.split("seed")[-1][:-5])):
    g = json.load(open(f))["results"][0]
    ah = {(a["round"], a["player_id"]): a for a in g["action_history"]}
    sh = {h["turn"]: h for h in g["strategic_history"]}
    props5 = sum(1 for p in ah[(5, 2)]["start_properties"] if p["owner"] == 2)
    loss = 0; loss_plain = 0
    for t in range(5, 10):
        end = ah[(t + 1, 1)]["start_units"]; nxt = {u["unit_id"] for u in ah[(t + 1, 2)]["start_units"]}
        for u in end:
            if u["player_id"] == 2 and u["unit_id"] not in nxt:
                loss += 1
                loss_plain += b.terrain[(u["x"], u["y"])] == "平地"
    y = collections.Counter(u["y"] for t in range(5, 10) for u in ah[(t + 1, 1)]["start_units"] if u["player_id"] == 2)
    forest = sum(1 for t in range(5, 10) for u in ah[(t + 1, 1)]["start_units"] if u["player_id"] == 2 and b.terrain[(u["x"], u["y"])] == "森")
    en = {t: sum(1 for u in sh[t]["units"] if u["player_id"] == 1) for t in (11, 14)}
    rows.append(dict(seed=os.path.basename(f), T5拠点=props5, 損耗T5_9=loss, 平地での損耗=loss_plain, 森にいた延べ=forest,
                     T11敵=en[11], T14敵=en[14], 結果=g["result"], tt=g["thinking_times"].get("2", [])))
for k in ("T5拠点", "損耗T5_9", "平地での損耗", "森にいた延べ", "T11敵", "T14敵"):
    print(f"{k}: 平均 {st.mean(r[k] for r in rows):.2f}  ({[r[k] for r in rows]})")
print("結果", collections.Counter(r["結果"] for r in rows))
tt = [x for r in rows for x in r["tt"]]
print(f"思考時間 平均 {st.mean(tt):.0f} ms 最大 {max(tt):.0f} ms")
