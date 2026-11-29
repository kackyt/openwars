"""人間の攻撃ごとに、その時点で選べた標的を挙げ、どの採点が人間の選択を 1 位にするかを数える（診断用）。

盤面は TurnSnapshot（P2 手番開始）から、その手番のイベント（移動・攻撃・撃破・合流・生産）を順に再生して、
各攻撃の直前の状態にする。攻撃役の候補標的:
  - 間接（射程の最小が 2 以上）: 今の位置から射程内（移動前の攻撃のみ）
  - 直接: 手番開始位置から届く空きマス（または今の位置）の隣にいる敵
期待ダメージは乱数補正なし（breakthrough.damage）。脅威は「その敵が次の手番に、自軍のどれか 1 体へ
与えうる最大の期待損害の価値」。到達は ZOC・敵マス通過不可の breakthrough.reachable（直接）、射程（間接）。
"""
import json, sys, os, collections
sys.path.insert(0, os.path.dirname(__file__))
import breakthrough as b
COST = {k: int(v["コスト"]) for k, v in b.units_md.items()}
es = [json.loads(l) for l in open("battle_map42_v200_vs_human.jsonl", encoding="utf-8")]
props_owner = {}
for e in es:
    if e["event"] == "TurnSnapshot":
        last_props = {(p["x"], p["y"]): p["owner"] for p in e["properties"]}


def weapon_min(t):
    md = b.units_md[t]; w = b.weapons.get(md["武器1"]) if md["武器1"] else None
    return w[0] if w else 1


def threat(enemy, hp, own, occ):
    """敵（HP hp）が次の手番に自軍 1 体へ与えうる最大の期待損害の価値。"""
    if hp <= 0:
        return 0
    e = dict(enemy, hp=hp)
    md = b.units_md[e["unit_type"]]
    w1 = b.weapons.get(md["武器1"]) if md["武器1"] else None
    best = 0
    if w1 and w1[0] >= 2:
        for t in own:
            d = b.dist((e["x"], e["y"]), (t["x"], t["y"]))
            if w1[0] <= d <= w1[1]:
                best = max(best, min(b.damage(e, t, d, False), t["hp"]) * COST[t["unit_type"]] // 100)
    else:
        reach = b.reachable(e, occ)
        for t in own:
            tp = (t["x"], t["y"])
            if any(b.dist(r, tp) == 1 for r in reach):
                best = max(best, min(b.damage(e, t, 1, True), t["hp"]) * COST[t["unit_type"]] // 100)
    return best


rows = []
for t in range(5, 15):
    snap = [e for e in es if e["event"] == "TurnSnapshot" and e["turn"] == t and e["player"] == 2][0]
    owner = {(p["x"], p["y"]): p["owner"] for p in snap["properties"]}
    units = {u["entity_index"]: {"unit_id": u["entity_index"], "player_id": u["player"], "x": u["x"], "y": u["y"],
                                 "unit_type": b.EN2JA[u["unit_type"]], "hp": u["hp"]} for u in snap["units"]}
    start_pos = {i: (u["x"], u["y"]) for i, u in units.items()}
    turn_events = [e for e in es if e["turn"] == t and e["player"] == 2]
    for e in turn_events:
        k = e["event"]
        if k == "UnitProduced":
            units[e["entity"]] = {"unit_id": e["entity"], "player_id": 2, "x": e["x"], "y": e["y"], "unit_type": b.EN2JA[e["unit_type"]], "hp": 100}
        elif k == "UnitMoved" and e["entity"] in units:
            units[e["entity"]]["x"], units[e["entity"]]["y"] = e["to"]
        elif k == "UnitMerged":
            units.pop(e["source"], None)
        elif k == "UnitAttacked" and e["attacker"] in units and e["defender"] in units:
            a = units[e["attacker"]]
            own = [u for u in units.values() if u["player_id"] == 2]
            foes = [u for u in units.values() if u["player_id"] == 1]
            occ = {(u["x"], u["y"]): u for u in units.values()}
            # 候補標的
            cands = []
            if weapon_min(a["unit_type"]) >= 2:
                lo, hi = b.weapons[b.units_md[a["unit_type"]]["武器1"]][:2]
                for f in foes:
                    d = b.dist((a["x"], a["y"]), (f["x"], f["y"]))
                    if lo <= d <= hi:
                        cands.append((f, b.damage(a, f, d, False), 0))
            else:
                sp = start_pos.get(e["attacker"], (a["x"], a["y"]))
                a0 = dict(a, x=sp[0], y=sp[1])
                occ0 = {q: u for q, u in occ.items() if u["unit_id"] != a["unit_id"]}
                reach = b.reachable(a0, occ0) | {sp}
                for f in foes:
                    fp = (f["x"], f["y"])
                    tiles = [r for r in reach if b.dist(r, fp) == 1 and (r not in occ0)]
                    if not tiles:
                        continue
                    # 攻撃マスは防御が最大のマス
                    r = max(tiles, key=lambda q: b.defense[b.terrain[q]])
                    dmg = b.damage(a, f, 1, r != sp)
                    left = max(0, f["hp"] - dmg)
                    counter = 0
                    if left > 0:
                        # 反撃（攻撃役のマスの地形で）
                        fake_a = dict(a, x=r[0], y=r[1])
                        cdmg = b.damage(dict(f, hp=left), fake_a, 1, False)
                        counter = min(cdmg, a["hp"]) * COST[a["unit_type"]] // 100
                    cands.append((f, dmg, counter))
            if len(cands) < 2:
                pass
            else:
                scored = []
                for f, dmg, counter in cands:
                    left = max(0, f["hp"] - dmg)
                    rep = min(20, 100 - left) if left > 0 and owner.get((f["x"], f["y"])) == 1 else 0
                    th0 = threat(f, f["hp"], own, occ); th1 = threat(f, left + rep, own, occ)
                    A = COST[f["unit_type"]] * min(dmg, f["hp"]) // 100
                    scored.append(dict(id=f["unit_id"], A=A, B=(left == 0, A), C=th0 - th1, D=th0 - th1 - counter))
                chosen = e["defender"]
                res = {}
                for key in ("A", "B", "C", "D"):
                    top = max(s[key] for s in scored)
                    tops = [s["id"] for s in scored if s[key] == top]
                    res[key] = chosen in tops and len(tops) == 1
                rows.append(dict(t=t, attacker=a["unit_type"], n=len(cands), **res))
        # 攻撃の結果を盤面へ
        if k == "UnitAttacked":
            if e["defender"] in units:
                units[e["defender"]]["hp"] = e["defender_hp_after"]
            if e["attacker"] in units:
                units[e["attacker"]]["hp"] = e["attacker_hp_after"]
        elif k == "UnitDestroyed":
            units.pop(e["entity"], None)

print(f"候補が 2 つ以上あった人間の攻撃: {len(rows)} 回（T5-T14）")
for key, label in (("A", "価格×削ったHP"), ("B", "撃破優先→価格×HP"), ("C", "脅威の減少"), ("D", "脅威の減少−反撃")):
    print(f"  {label}: 人間の選択を 1 位にした割合 {sum(r[key] for r in rows)/len(rows):.0%}")
by = collections.defaultdict(list)
for r in rows:
    by["間接" if r["attacker"] in ("ロケットランチャー", "重自走砲", "対空ミサイル", "砲台") else "直接"].append(r)
for g, rs in by.items():
    print(f"  {g}（{len(rs)} 回）: " + "  ".join(f"{k} {sum(r[k] for r in rs)/len(rs):.0%}" for k in "ABCD"))
