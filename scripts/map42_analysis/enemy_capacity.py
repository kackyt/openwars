"""V200（P1）の生産が何で決まっているか（資金・所有拠点・空き生産口）を手番ごとに並べる（診断用）。"""
import glob, json, re, sys, statistics as st
from collections import defaultdict
sys.path.insert(0, __file__.rsplit("/", 1)[0])
import breakthrough as b

PROD_TERRAIN = {"首都", "都市", "工場"}  # 地上部隊を生産できる拠点（空港は航空部隊）


def slots(props, end_units, owner=1):
    """手番 T 終了時に P1 が使える地上生産口の数（P1 所有・首都 3 マス内・空き）。"""
    occ = {(u["x"], u["y"]) for u in end_units}
    own = [(p["x"], p["y"]) for p in props if p["owner"] == owner and b.dist((p["x"], p["y"]), b.CAPITAL_P1) <= 3]
    ground = [q for q in own if b.terrain[q] in PROD_TERRAIN]
    return len(own), sum(1 for q in own if q not in occ), sum(1 for q in ground if q not in occ)


def human(path):
    es = [json.loads(l) for l in open(path, encoding="utf-8")]
    snaps = {(e["turn"], e["player"]): e for e in es if e["event"] == "TurnSnapshot"}
    ends = {(s, t): (st_, en) for s, t, st_, en, _, _ in b.load_human_game(path, range(1, 15))}
    prod = defaultdict(int)
    for e in es:
        if e["event"] == "UnitProduced" and e["player"] == 1:
            prod[e["turn"]] += 1
    rows = {}
    for t in range(8, 14):
        s1 = snaps.get((t + 1, 1))
        if not s1:
            continue
        funds = dict(map(tuple, s1["players_funds"]))[1]
        props = s1["properties"]
        n_props = sum(1 for p in props if p["owner"] == 1)
        _, end_units = ends[("human", t)]
        rows[t] = (funds, n_props, *slots(props, end_units), prod[t + 1])
    return rows


def ai(root):
    acc = defaultdict(list)
    for path in glob.glob(f"{root}/seed*.json"):
        g = json.load(open(path))["results"][0]
        ah = {(a["round"], a["player_id"]): a for a in g["action_history"]}
        mets = {m.get("turn", m.get("round")): m for m in g["metrics"]}
        for t in range(8, 14):
            a1n = ah.get((t + 1, 1))
            if not a1n:
                continue
            props = a1n["start_properties"]
            n_props = sum(1 for p in props if p["owner"] == 1)
            # 手番開始時の資金は ai 結果に無いので、生産額の和で下限を出す
            spent = 0
            for s in a1n["actions"]:
                m = re.search(r"unit_type: (\w+)", s)
                if s.startswith("Produce") and m:
                    spent += int(b.units_md[b.EN2JA[m.group(1)]]["コスト"])
            acc[t].append((spent, n_props, *slots(props, a1n["start_units"]), len(b.produced_positions(a1n["actions"]))))
    return {t: tuple(round(st.mean(v[i] for v in vs), 1) for i in range(6)) for t, vs in acc.items()}


print("人間戦: T | P1資金(T+1開始) | P1所有拠点 | 首都3内の所有拠点 | うち空き | 空き地上生産口 | T+1生産数")
for t, r in human(sys.argv[1]).items():
    print("T%d" % t, r)
print("AI戦(12局平均): T | P1生産額(T+1) | P1所有拠点 | 首都3内の所有拠点 | うち空き | 空き地上生産口 | T+1生産数")
for t, r in sorted(ai(sys.argv[2]).items()):
    print("T%d" % t, r)
