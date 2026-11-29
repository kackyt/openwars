"""T7〜T11 の P2 の攻撃を、兵種別・撃破/非撃破別に人間戦と AI 戦で比べる（診断用）。"""
import json, glob, sys, os, collections, statistics as st
sys.path.insert(0, os.path.dirname(__file__))
import breakthrough as b
cost = {k: int(v["コスト"]) for k, v in b.units_md.items()}
T = range(int(sys.argv[2]) if len(sys.argv) > 2 else 7, (int(sys.argv[3]) if len(sys.argv) > 3 else 11) + 1)


def human(path):
    # 人間ログのユニットIDは再利用されるので、兵種は攻撃した時点の値で引く
    es = [json.loads(l) for l in open(path, encoding="utf-8")]
    typ = {}
    snaps = {e["turn"]: e for e in es if e["event"] == "TurnSnapshot" and e["player"] == 2}
    att = []
    for e in es:
        if e["event"] == "TurnSnapshot":
            for u in e["units"]:
                typ[u["entity_index"]] = b.EN2JA[u["unit_type"]]
        elif e["event"] == "UnitProduced":
            typ[e["entity"]] = b.EN2JA[e["unit_type"]]
        elif e["event"] == "UnitAttacked" and e["player"] == 2 and e["turn"] in T:
            att.append((e["turn"], typ[e["attacker"]], e["defender"], e["defender_hp_before"] - e["defender_hp_after"],
                        e["attacker_hp_before"] - e["attacker_hp_after"], e["defender_hp_after"] == 0))
    units = {t: sum(1 for u in snaps[t]["units"] if u["player"] == 2) for t in T}
    foes = {t: sum(1 for u in snaps[t]["units"] if u["player"] == 1) for t in T}
    return [att], [units], [foes]


def ai(root):
    A, U, F = [], [], []
    for f in glob.glob(root + "/seed*.json"):
        g = json.load(open(f))["results"][0]
        ah = {(a["round"], a["player_id"]): a for a in g["action_history"]}
        att = []
        for t in T:
            end = {u["unit_id"] for u in ah[(t + 1, 1)]["start_units"]}
            for e in g["invasion_events"]:
                if e["type"] == "unit_attacked" and e["player_id"] == 2 and e["turn"] == t:
                    att.append((t, e["attacker_unit_type"], e["defender_id"],
                                e["damage_value_dealt"] * 100 / cost[e["defender_unit_type"]],
                                e["counter_value_received"] * 100 / cost[e["attacker_unit_type"]],
                                e["defender_id"] not in end))
        A.append(att)
        U.append({t: sum(1 for u in ah[(t, 2)]["start_units"] if u["player_id"] == 2) for t in T})
        F.append({t: sum(1 for u in ah[(t, 2)]["start_units"] if u["player_id"] == 1) for t in T})
    return A, U, F


def report(name, A, U, F):
    n = len(A)
    by = collections.defaultdict(lambda: [0, 0.0, 0.0])
    kills = dealt = dealt_kill = counter = 0
    for att in A:
        killed_ids = set()
        for t, typ, d, dmg, cnt, kill in att:
            r = by[typ]; r[0] += 1; r[1] += dmg; r[2] += cnt
            dealt += dmg; counter += cnt
            if kill and (t, d) not in killed_ids:
                kills += 1; killed_ids.add((t, d))
        # 撃破した敵に入ったダメージ
        dead = {(t, d) for t, _, d, _, _, k in att if k}
        dealt_kill += sum(dmg for t, _, d, dmg, _, _ in att if (t, d) in dead)
    print(f"{name}: 自軍数(手番開始平均) {st.mean(st.mean(u.values()) for u in U):.1f}  敵数 {st.mean(st.mean(f.values()) for f in F):.1f}")
    print(f"   攻撃 {sum(len(a) for a in A)/n:.1f}回  与HP {dealt/n:.0f}（撃破した敵へ {dealt_kill/n:.0f}）  撃破 {kills/n:.1f}  被反撃HP {counter/n:.0f}")
    for typ, (c, d, k) in sorted(by.items(), key=lambda kv: -kv[1][1]):
        print(f"     {typ}: {c/n:.1f}回 与{d/n:.0f} (1回{d/c:.0f}) 反撃{k/n:.0f}")


if __name__ == "__main__":
    report("人間", *human("battle_map42_v200_vs_human.jsonl"))
    report("AI(12局平均)", *ai(sys.argv[1]))
