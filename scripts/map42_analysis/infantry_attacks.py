"""T7〜T11 の歩兵の攻撃を、人間戦と AI 戦で分解して比べる（診断用）。"""
import json, glob, sys, os, collections, statistics as st
sys.path.insert(0, os.path.dirname(__file__))
import breakthrough as b
cost = {k: int(v["コスト"]) for k, v in b.units_md.items()}
T = range(7, 12)


def human(path):
    es = [json.loads(l) for l in open(path, encoding="utf-8")]
    pos, typ = {}, {}
    rows = []
    for e in es:
        k = e["event"]
        if k == "TurnSnapshot":
            for u in e["units"]:
                pos[u["entity_index"]] = (u["x"], u["y"]); typ[u["entity_index"]] = b.EN2JA[u["unit_type"]]
        elif k == "UnitProduced":
            pos[e["entity"]] = (e["x"], e["y"]); typ[e["entity"]] = b.EN2JA[e["unit_type"]]
        elif k == "UnitMoved":
            pos[e["entity"]] = tuple(e["to"])
        elif k == "UnitAttacked" and e["player"] == 2 and e["turn"] in T and typ.get(e["attacker"]) == "軽歩兵":
            a, d = pos[e["attacker"]], pos[e["defender"]]
            rows.append(dict(at=b.terrain[a], dt=b.terrain[d], dtype=typ[e["defender"]], ahp=e["attacker_hp_before"],
                             dhp=e["defender_hp_before"], dmg=e["defender_hp_before"] - e["defender_hp_after"],
                             cnt=e["attacker_hp_before"] - e["attacker_hp_after"], kill=e["defender_hp_after"] == 0))
    return rows, 1


def ai(root):
    rows, n = [], 0
    for f in glob.glob(root + "/seed*.json"):
        g = json.load(open(f))["results"][0]; n += 1
        ah = {(a["round"], a["player_id"]): a for a in g["action_history"]}
        for t in T:
            start = {u["unit_id"]: u for u in ah[(t, 2)]["start_units"]}
            end = {u["unit_id"]: u for u in ah[(t + 1, 1)]["start_units"]}
            hp_now = {i: u["hp"] for i, u in start.items()}
            for e in g["invasion_events"]:
                if e["type"] != "unit_attacked" or e["player_id"] != 2 or e["turn"] != t or e["attacker_unit_type"] != "軽歩兵":
                    continue
                a = end.get(e["attacker_id"]) or start.get(e["attacker_id"])
                d = start.get(e["defender_id"])
                if not a or not d:
                    continue
                dmg = e["damage_value_dealt"] * 100 / cost[e["defender_unit_type"]]
                cnt = e["counter_value_received"] * 100 / cost["軽歩兵"]
                dhp = hp_now.get(e["defender_id"], d["hp"]); ahp = hp_now.get(e["attacker_id"], a["hp"])
                rows.append(dict(at=b.terrain[(a["x"], a["y"])], dt=b.terrain[(d["x"], d["y"])], dtype=e["defender_unit_type"],
                                 ahp=ahp, dhp=dhp, dmg=dmg, cnt=cnt, kill=dmg >= dhp - 0.5))
                hp_now[e["defender_id"]] = max(0, dhp - dmg); hp_now[e["attacker_id"]] = max(0, ahp - cnt)
    return rows, n


def report(name, rows, n):
    print(f"== {name}: 歩兵の攻撃 {len(rows)/n:.1f}回/局  1回の与HP {st.mean(r['dmg'] for r in rows):.1f}  反撃 {st.mean(r['cnt'] for r in rows):.1f}  撃破率 {sum(r['kill'] for r in rows)/len(rows):.0%}")
    print(f"   攻撃前の標的HP 平均 {st.mean(r['dhp'] for r in rows):.0f}（50以下の標的 {sum(r['dhp']<=50 for r in rows)/len(rows):.0%}）  攻撃役のHP 平均 {st.mean(r['ahp'] for r in rows):.0f}")
    for key, label in (("at", "攻撃役の地形"), ("dt", "標的の地形"), ("dtype", "標的の兵種")):
        c = collections.Counter(r[key] for r in rows)
        print(f"   {label}: " + ", ".join(f"{k} {v/n:.1f}" for k, v in c.most_common(5)))


if __name__ == "__main__":
    report("人間", *human("battle_map42_v200_vs_human.jsonl"))
    report("AI", *ai(sys.argv[1]))
