"""自手番の始めに攻撃できた（届く敵がいた）のに攻撃しなかった自軍を、兵種別・その手番の行動別に数える（診断用）。"""
import json, glob, sys, os, collections
sys.path.insert(0, os.path.dirname(__file__))
import breakthrough as b
T = range(7, 12)


def can_attack(u, occ, foes):
    """届く敵がいるか（直接: 移動後に隣接、間接: 動かずに射程内）。武器の相性は base_damage で見る。"""
    p = (u["x"], u["y"])
    md = b.units_md[u["unit_type"]]
    for wname in (md["武器1"], md["武器2"]):
        if not wname or wname not in b.weapons:
            continue
        lo, hi, dm = b.weapons[wname]
        if lo >= 2:  # 間接
            if any(lo <= b.dist(p, (f["x"], f["y"])) <= hi and dm.get(f["unit_type"], 0) > 0 for f in foes):
                return True
        else:
            reach = b.reachable(u, occ)
            for f in foes:
                if dm.get(f["unit_type"], 0) <= 0:
                    continue
                fp = (f["x"], f["y"])
                if any(b.dist(r, fp) == 1 and (r == p or r not in occ) for r in reach):
                    return True
    return False


def analyze_ai(root):
    c = collections.Counter(); n = 0
    for f in glob.glob(root + "/seed*.json"):
        g = json.load(open(f))["results"][0]; n += 1
        ah = {(a["round"], a["player_id"]): a for a in g["action_history"]}
        for t in T:
            start = ah[(t, 2)]["start_units"]
            occ = {(u["x"], u["y"]): u for u in start if u.get("transporting_by") is None}
            foes = [u for u in start if u["player_id"] == 1]
            end = {u["unit_id"]: (u["x"], u["y"]) for u in ah[(t + 1, 1)]["start_units"]}
            atk = {e["attacker_id"] for e in g["invasion_events"] if e["type"] == "unit_attacked" and e["player_id"] == 2 and e["turn"] == t}
            cap = {e["unit_id"] for e in g["invasion_events"] if e["type"] == "property_capture_progressed" and e["player_id"] == 2 and e["turn"] == t}
            for u in start:
                if u["player_id"] != 2 or u.get("transporting_by") is not None:
                    continue
                if not can_attack(u, occ, foes):
                    continue
                k = "攻撃した" if u["unit_id"] in atk else "占領" if u["unit_id"] in cap else "移動" if end.get(u["unit_id"]) != (u["x"], u["y"]) else "待機（動かず）"
                c[(u["unit_type"], k)] += 1
    return c, n


if __name__ != "__main__":
    pass
else:
  c, n = analyze_ai(sys.argv[1])
  tot = collections.Counter()
  for (typ, k), v in c.items():
      tot[k] += v
  print("攻撃できた自軍（T7-T11）の行動 /局:", {k: round(v / n, 1) for k, v in tot.most_common()})
  for k, v in sorted(c.items(), key=lambda kv: -kv[1]):
      print("  ", k, round(v / n, 1))
