"""版ごとの主要指標を同じ数え方で 1 表にする（診断用）。引数: 名前=ディレクトリ ..."""
import json, glob, sys, os, collections, statistics as st
sys.path.insert(0, os.path.dirname(__file__))
import breakthrough as b
cost = {k: int(v["コスト"]) for k, v in b.units_md.items()}
T = range(7, 12)


def ai(root):
    r = collections.defaultdict(float); n = 0; tt = []; res = collections.Counter()
    for f in glob.glob(root + "/seed*.json"):
        g = json.load(open(f))["results"][0]; n += 1
        ah = {(x["round"], x["player_id"]): x for x in g["action_history"]}
        sh = {h["turn"]: h for h in g["strategic_history"]}
        res[g["result"]] += 1
        tt += g["thinking_times"].get("2", [])
        r["T5拠点"] += sum(1 for p in ah[(5, 2)]["start_properties"] if p["owner"] == 2)
        for t in T:
            hp = {u["unit_id"]: u["hp"] for u in ah[(t, 2)]["start_units"]}
            for e in sorted([e for e in g["invasion_events"] if e["type"] == "unit_attacked" and e["player_id"] == 2 and e["turn"] == t], key=lambda e: e["step"]):
                dmg = e["damage_value_dealt"] * 100 / cost[e["defender_unit_type"]]
                before = hp.get(e["defender_id"], 100); hp[e["defender_id"]] = max(0, before - dmg)
                kill = hp[e["defender_id"]] <= 0.5
                r["攻撃"] += 1; r["与HP"] += dmg; r["撃破"] += kill
                if e["attacker_unit_type"] == "軽歩兵":
                    r["歩兵攻撃"] += 1; r["歩兵撃破"] += kill; r["歩兵反撃"] += e["counter_value_received"] * 100 / cost["軽歩兵"]
                if e["attacker_unit_type"] == "ロケットランチャー":
                    r["ロケット攻撃"] += 1
        for t in range(5, 10):
            end = ah[(t + 1, 1)]["start_units"]; nxt = {u["unit_id"] for u in ah[(t + 1, 2)]["start_units"]}
            r["損耗T5-9"] += sum(1 for u in end if u["player_id"] == 2 and u["unit_id"] not in nxt)
        r["T11敵"] += sum(1 for u in sh[11]["units"] if u["player_id"] == 1)
        r["T14敵"] += sum(1 for u in sh[14]["units"] if u["player_id"] == 1)
    out = {k: v / n for k, v in r.items()}
    out["歩兵撃破率"] = r["歩兵撃破"] / max(r["歩兵攻撃"], 1)
    out["思考ms"] = st.mean(tt)
    out["勝敗"] = dict(res)
    return out


keys = ["T5拠点", "攻撃", "与HP", "撃破", "歩兵攻撃", "歩兵撃破", "歩兵撃破率", "歩兵反撃", "ロケット攻撃", "損耗T5-9", "T11敵", "T14敵", "思考ms", "勝敗"]
human = {"T5拠点": 15, "攻撃": 70, "与HP": 2969, "撃破": 37, "歩兵攻撃": 40, "歩兵撃破": 25, "歩兵撃破率": 25 / 40, "歩兵反撃": 706, "ロケット攻撃": 12, "損耗T5-9": 15, "T11敵": 16, "T14敵": 0, "思考ms": "-", "勝敗": "-"}
cols = [("人間", human)] + [(a.split("=")[0], ai(a.split("=")[1])) for a in sys.argv[1:]]
print("指標 | " + " | ".join(c[0] for c in cols))
for k in keys:
    vals = []
    for _, d in cols:
        v = d.get(k, "-")
        vals.append(f"{v:.0%}" if k == "歩兵撃破率" and isinstance(v, float) else (f"{v:.1f}" if isinstance(v, float) else str(v)))
    print(f"{k} | " + " | ".join(vals))
