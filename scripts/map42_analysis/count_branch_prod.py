"""branch_sim の出力から、分岐した最初のラウンドで V200（P1）が生産した数を数える（新しく現れた P1 の unit_id）。"""
import json, sys, glob, statistics as st
vals = []
for f in sorted(glob.glob(sys.argv[1] + "/seed*.json")):
    r = json.load(open(f))["results"][0]["strategic_history"]
    before = {u["unit_id"] for u in r[0]["units"]}
    new = [u for u in r[1]["units"] if u["player_id"] == 1 and u["unit_id"] not in before]
    vals.append(len(new))
print(sys.argv[1], "P1生産(生存分):", vals, "平均", round(st.mean(vals), 2))
