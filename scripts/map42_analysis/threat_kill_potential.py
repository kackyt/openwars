"""次の敵手番にこちらを攻撃してくる敵（事後に実際に攻撃した敵）を、自手番にどれだけ倒せたかの試算（診断用）。

攻撃役: 動かずに撃てる間接部隊 / 森・都市のマスから殴れる歩兵（今いるマス、または届く空いた森・都市マス）。
割当は貪欲: 間接部隊で削ってから歩兵で仕上げる。標的は「倒しきれる見込みがある順」（残りHPが小さい順）。
ダメージは乱数補正なしの期待値（保守側）。各攻撃役は 1 回、各マスは 1 体まで。
"""
import json, glob, sys, os, collections
sys.path.insert(0, os.path.dirname(__file__))
import breakthrough as b
SAFE = {"森", "都市", "首都", "工場", "空港"}
T = range(7, 12)
root = sys.argv[1]
pot = act = thr = 0; n = 0
for f in glob.glob(root + "/seed*.json"):
    g = json.load(open(f))["results"][0]; n += 1
    ah = {(a["round"], a["player_id"]): a for a in g["action_history"]}
    for t in T:
        start = ah[(t, 2)]["start_units"]
        occ = {(u["x"], u["y"]): u for u in start if u.get("transporting_by") is None}
        own = [u for u in start if u["player_id"] == 2 and u.get("transporting_by") is None]
        after = {u["unit_id"] for u in ah[(t + 1, 1)]["start_units"]}
        attackers_next = {e["attacker_id"] for e in g["invasion_events"]
                          if e["type"] == "unit_attacked" and e["player_id"] == 1 and e["turn"] == t + 1 and e["defender_player_id"] == 2}
        threats = [u for u in start if u["player_id"] == 1 and (u["unit_id"] in attackers_next or u["unit_id"] not in after)]
        threats = [u for u in threats if u["unit_id"] in attackers_next or u["unit_id"] not in after]
        # 事前の脅威: 手番の始めの盤面で、自軍の部隊に攻撃できる位置へ届く敵（間接は射程内）
        own_pos = {(u["x"], u["y"]) for u in own}
        thr_ids = set()
        for e in start:
            if e["player_id"] != 1 or e.get("transporting_by") is not None:
                continue
            md = b.units_md[e["unit_type"]]
            w1 = b.weapons.get(md["武器1"]) if md["武器1"] else None
            ep = (e["x"], e["y"])
            if w1 is not None and w1[0] >= 2:
                if any(w1[0] <= b.dist(ep, q) <= w1[1] for q in own_pos):
                    thr_ids.add(e["unit_id"])
            else:
                if any(b.dist(r, q) == 1 for r in b.reachable(e, occ) for q in own_pos):
                    thr_ids.add(e["unit_id"])
        thr += len(thr_ids)
        act += sum(1 for i in thr_ids if i not in after)
        # 試算
        hp = {u["unit_id"]: u["hp"] for u in start if u["player_id"] == 1}
        used_units = set(); used_tiles = set(occ)
        options = collections.defaultdict(list)  # target -> [(stage, damage, unit, tile)]
        for u in own:
            p = (u["x"], u["y"])
            md = b.units_md[u["unit_type"]]
            w1 = b.weapons.get(md["武器1"]) if md["武器1"] else None
            indirect = w1 is not None and w1[0] >= 2
            for e in start:
                if e["unit_id"] not in thr_ids:
                    continue
                ep = (e["x"], e["y"])
                if indirect:
                    d = b.damage(u, e, b.dist(p, ep), False)
                    if d > 0:
                        options[e["unit_id"]].append((0, d, u["unit_id"], p))
                elif u["unit_type"] in ("軽歩兵", "重歩兵"):
                    tiles = [r for r in b.reachable(u, occ) if b.dist(r, ep) == 1 and b.terrain[r] in SAFE and (r == p or r not in occ)]
                    for r in tiles:
                        d = b.damage(u, e, 1, r != p)
                        if d > 0:
                            options[e["unit_id"]].append((1, d, u["unit_id"], r))
        kills = 0
        for tid in sorted(options, key=lambda i: hp[i]):
            need = hp[tid]; plan = []; tiles = set()
            for stage, d, uid, tile in sorted(options[tid], key=lambda o: (o[0], -o[1])):
                if uid in used_units or (stage == 1 and tile != next((x for x in [tile] if x in used_tiles and occ.get(x, {}).get("unit_id") != uid), None) and tile in used_tiles and occ.get(tile, {}).get("unit_id") != uid) or tile in tiles:
                    continue
                plan.append((uid, tile)); tiles.add(tile); need -= d
                if need <= 0:
                    break
            if need <= 0:
                kills += 1
                for uid, tile in plan:
                    used_units.add(uid); used_tiles.add(tile)
        pot += kills
print(f"脅威（自軍を攻撃できる位置へ届く敵）: 手番の始めに延べ {thr/n:.1f}/局（T7-T11）")
print(f"  そのうち実際に自手番で倒した数: {act/n:.1f}/局")
print(f"  試算で倒せた数（間接で削って歩兵で仕上げ、守りやすいマスからだけ）: {pot/n:.1f}/局")
