"""ロケットランチャー（射程2〜3、移動後は撃てない）の手番ごとの使われ方を、人間戦とAI戦で比べる（診断用）。

各手番（V4/人間の P2 手番、T7〜T11）の開始時にいたロケット 1 門ごとに:
  fired       : その手番に撃った
  stay_target : 撃たず、動かず、開始位置から射程内に敵がいた（撃てたのに撃っていない）
  move_target : 撃たず、動いた。開始位置から射程内に敵がいた（撃てたのに動いた）
  move_none   : 撃たず、動いた。開始位置から射程内に敵がいなかった
  stay_none   : 撃たず、動かず、射程内に敵がいなかった
"""
import json, glob, sys, collections
sys.path.insert(0, __file__.rsplit("/", 1)[0])
import breakthrough as b

ROCKET = "ロケットランチャー"
T = range(7, 12)


def classify(start, end_pos, fired_ids):
    out = []
    foes = [(u["x"], u["y"]) for u in start if u["player_id"] == 1 and u.get("transporting_by") is None]
    for u in start:
        if u["player_id"] != 2 or u["unit_type"] != ROCKET:
            continue
        p = (u["x"], u["y"])
        in_range = [f for f in foes if 2 <= b.dist(p, f) <= 3]
        if u["unit_id"] in fired_ids:
            cat = "fired"
        else:
            moved = end_pos.get(u["unit_id"], p) != p
            cat = ("move_" if moved else "stay_") + ("target" if in_range else "none")
        out.append((cat, p, end_pos.get(u["unit_id"]), len(in_range), u["hp"]))
    return out


def ai(root):
    res = collections.defaultdict(list)
    for f in sorted(glob.glob(root + "/seed*.json")):
        g = json.load(open(f))["results"][0]
        ah = {(a["round"], a["player_id"]): a for a in g["action_history"]}
        for t in T:
            start = ah[(t, 2)]["start_units"]
            end = {u["unit_id"]: (u["x"], u["y"]) for u in ah[(t + 1, 1)]["start_units"]}
            fired = {e["attacker_id"] for e in g["invasion_events"]
                     if e["type"] == "unit_attacked" and e["player_id"] == 2 and e["turn"] == t}
            for r in classify(start, end, fired):
                res[t].append((f.rsplit("/", 1)[1],) + r)
    return res


def human(path):
    es = [json.loads(l) for l in open(path, encoding="utf-8")]
    res = collections.defaultdict(list)
    starts = {e["turn"]: e for e in es if e["event"] == "TurnSnapshot" and e["player"] == 2}
    for t in T:
        start = [{"unit_id": u["entity_index"], "player_id": u["player"], "x": u["x"], "y": u["y"],
                  "unit_type": b.EN2JA[u["unit_type"]], "hp": u["hp"]} for u in starts[t]["units"]]
        end = {}
        fired = set()
        for e in es:
            if e["turn"] == t and e["player"] == 2:
                if e["event"] == "UnitMoved":
                    end[e["entity"]] = tuple(e["to"])
                if e["event"] == "UnitAttacked":
                    fired.add(e["attacker"])
        for r in classify(start, end, fired):
            res[t].append(("human",) + r)
    return res


def summary(name, res, games):
    cats = ["fired", "stay_target", "move_target", "move_none", "stay_none"]
    tot = collections.Counter(r[1] for t in T for r in res[t])
    n = sum(tot.values())
    print(f"{name}: ロケット延べ {n / games:.1f} 門・手番/局  " +
          "  ".join(f"{c} {tot[c] / games:.1f}" for c in cats))
    for t in T:
        c = collections.Counter(r[1] for r in res[t])
        print(f"   T{t}: " + "  ".join(f"{k} {c[k] / games:.1f}" for k in cats))


if __name__ == "__main__":
    h = human(sys.argv[1])
    a = ai(sys.argv[2])
    summary("人間", h, 1)
    summary("AI(12局平均)", a, 12)
    print("\nAI の撃たなかった手番（seed, T, 分類, 開始位置→終了位置, 射程内の敵数, HP）:")
    for t in T:
        for r in a[t]:
            if r[1] != "fired":
                print("  ", r[0], f"T{t}", r[1], r[2], "->", r[3], "敵", r[4], "hp", r[5])
