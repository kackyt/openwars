"""2つの 12 局（同じ seed）を、序盤の拠点・ロケット・敵残存・敵生産で比べる（診断用）。"""
import json, glob, statistics as st, sys, os
sys.path.insert(0, os.path.dirname(__file__))
import breakthrough as b


def stats(root):
    out = {}
    for f in glob.glob(root + "/seed*.json"):
        g = json.load(open(f))["results"][0]
        ah = {(a["round"], a["player_id"]): a for a in g["action_history"]}
        sh = {h["turn"]: h for h in g["strategic_history"]}
        props5 = sum(1 for p in ah[(5, 2)]["start_properties"] if p["owner"] == 2)
        rk = {t: sum(1 for u in ah[(t, 2)]["start_units"] if u["player_id"] == 2 and u["unit_type"] == "ロケットランチャー") for t in (8, 10)}
        fired = sum(1 for e in g["invasion_events"] if e["type"] == "unit_attacked" and e["player_id"] == 2
                    and e["attacker_unit_type"] == "ロケットランチャー" and 7 <= e["turn"] <= 11)
        en = {t: sum(1 for u in sh[t]["units"] if u["player_id"] == 1) for t in (11, 14)}
        pr = {t: len(b.produced_positions(ah[(t, 1)]["actions"])) for t in (13, 14)}
        lost = sum(1 for e in g["invasion_events"] if e["type"] == "property_capture_progressed"
                   and e["player_id"] == 1 and e.get("completed") and e["y"] <= 6)
        out[os.path.basename(f)] = dict(T5所有拠点=props5, T8ロケット=rk[8], T10ロケット=rk[10], ロケット射撃T7_11=fired,
                                        T11敵残存=en[11], T13敵生産=pr[13], T14敵生産=pr[14], T14敵残存=en[14],
                                        自陣拠点喪失=lost, 勝敗=g["result"])
    return out


a, c = stats(sys.argv[1]), stats(sys.argv[2])
for k in next(iter(a.values())):
    if k == "勝敗":
        print("勝敗", sorted({v[k] for v in c.values()}))
        continue
    d = [c[s][k] - a[s][k] for s in a]
    better = sum(1 for x in d if x < 0) if k in ("T11敵残存", "T13敵生産", "T14敵生産", "T14敵残存", "自陣拠点喪失") else sum(1 for x in d if x > 0)
    print(f"{k}: 基準 {st.mean(v[k] for v in a.values()):.2f} / 変更 {st.mean(v[k] for v in c.values()):.2f}  差 {st.mean(d):+.2f}±{st.stdev(d):.2f}  改善 {better}/12")
