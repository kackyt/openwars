"""森の陣地線で失った自軍を、倒した敵ごとに分解し、その敵を直前の自手番に削れたかを調べる（診断用）。"""
import json, glob, sys, os, collections
sys.path.insert(0, os.path.dirname(__file__))
import breakthrough as b
RNG = {"ロケットランチャー": (2, 3), "重自走砲": (3, 5), "砲台": (3, 6), "軽自走砲": (2, 3)}
root = sys.argv[1]
killers = collections.Counter(); reach = collections.Counter(); n = 0; deaths = 0
examples = []
for f in sorted(glob.glob(root + "/seed*.json")):
    g = json.load(open(f))["results"][0]; n += 1
    ah = {(a["round"], a["player_id"]): a for a in g["action_history"]}
    for t in range(5, 10):
        end_p2 = {u["unit_id"]: u for u in ah[(t + 1, 1)]["start_units"]}   # 自手番 t の終わり = 敵手番 t+1 の始め
        nxt = {u["unit_id"] for u in ah[(t + 1, 2)]["start_units"]}          # 敵手番の後
        start_p2 = {u["unit_id"]: u for u in ah[(t, 2)]["start_units"]}      # 自手番 t の始め
        my_hits = collections.Counter(e["defender_id"] for e in g["invasion_events"]
                                      if e["type"] == "unit_attacked" and e["player_id"] == 2 and e["turn"] == t)
        enemy_atk = [e for e in g["invasion_events"] if e["type"] == "unit_attacked" and e["player_id"] == 1 and e["turn"] == t + 1]
        for uid, u in end_p2.items():
            if u["player_id"] != 2 or uid in nxt or b.terrain[(u["x"], u["y"])] != "森":
                continue
            deaths += 1
            hits = [e for e in enemy_atk if e["defender_id"] == uid]
            for e in hits:
                a = end_p2.get(e["attacker_id"])  # 敵手番の始めの位置（= 自手番の終わり）
                s = start_p2.get(e["attacker_id"])  # 自手番の始めの位置
                killers[(e["attacker_unit_type"], "間接" if e["attacker_unit_type"] in RNG else "直接")] += 1
                # その敵を直前の自手番に削れたか
                if s is None:
                    reach["自手番の始めにはいなかった（その後に生産・移動）"] += 1
                    continue
                sp = (s["x"], s["y"])
                indirect_in_range = any(
                    v["player_id"] == 2 and v["unit_type"] in RNG and RNG[v["unit_type"]][0] <= b.dist((v["x"], v["y"]), sp) <= RNG[v["unit_type"]][1]
                    for v in start_p2.values())
                hit = my_hits.get(e["attacker_id"], 0) > 0
                key = ("自手番に攻撃した" if hit else "攻撃していない") + (" / 自軍の間接の射程内にいた" if indirect_in_range else " / 間接の射程外")
                key += f" / 位置y={sp[1]}"
                reach[key] += 1
                if not hit and len(examples) < 6:
                    examples.append((os.path.basename(f), t, e["attacker_unit_type"], sp, "->", (a["x"], a["y"]) if a else None, "倒した自軍", (u["x"], u["y"])))
print(f"森で失った自軍: {deaths / n:.1f}/局")
print("倒した（攻撃した）敵の兵種 /局:", {k: round(v / n, 1) for k, v in killers.most_common()})
print("その敵を直前の自手番に削れたか /局:")
for k, v in reach.most_common():
    print("  ", k, round(v / n, 1))
for e in examples: print("  例", e)
