"""人間（P2）の手番開始時に、敵の各兵種が既存の「答え」の部隊で撃てる位置にいるかを数える（地形・遮蔽は無視した距離だけの近似）。"""
import json, collections, sys
sys.path.insert(0, ".")
from measure_v4_production import hex_distance
ev = [json.loads(l) for l in open(sys.argv[1] if len(sys.argv) > 1 else "../../battle_map42_v200_vs_human.jsonl")]
# 答えの部隊: (移動力, 射程min, 射程max, 間接か)
ANS = {"Missiles": (4, 2, 5, True), "HeavySpGun": (5, 3, 5, True), "Bomber": (7, 1, 1, False), "MdTank": (6, 1, 1, False),
       "Rockets": (4, 2, 3, True), "Recon": (6, 1, 1, False)}
CLASS = {"Bcopters": ["Missiles"], "Bomber": ["Missiles"], "Fighter": ["Missiles"],
         "Rockets": ["HeavySpGun", "Bomber"], "Artillery": ["HeavySpGun", "Bomber"], "HeavySpGun": ["HeavySpGun", "Bomber"],
         "AntiAir": ["MdTank"], "Missiles": ["MdTank"], "Tank": ["MdTank"]}
buys = collections.defaultdict(collections.Counter); cur = None; snap = {}
for e in ev:
    if e["event"] == "TurnSnapshot": cur = (e["turn"], e["player"]); snap[cur] = e
    elif e["event"] == "UnitProduced" and e["player"] == 2: buys[cur[0]][e["unit_type"]] += 1
def can_hit(a, e, now):
    mv, rmin, rmax, ind = ANS[a["unit_type"]]
    d = hex_distance((a["x"], a["y"]), (e["x"], e["y"]))
    if now:  # この手番に撃てる（間接は移動なし）
        return rmin <= d <= rmax if ind else d <= mv + rmax
    return d <= mv + rmax  # 次の手番までに撃てる位置へ行ける
for t in range(4, 14):
    s = snap[(t, 2)]
    mine = [u for u in s["units"] if u["player"] == 2]
    rows = []
    for e in s["units"]:
        if e["player"] != 1 or e["unit_type"] not in CLASS: continue
        ans = [a for a in mine if a["unit_type"] in CLASS[e["unit_type"]]]
        now = sum(can_hit(a, e, True) for a in ans)
        nxt = sum(can_hit(a, e, False) for a in ans)
        rows.append(f"{e['unit_type']}@{e['x']},{e['y']} 今{now}/次{nxt}")
    print(f"T{t} 購入{dict(buys[t])}\n   " + "; ".join(rows))
