"""人間（P2）が生産する直前の盤面（human_p2end.py の出力）で、両軍の兵種別の数・森の占有・接敵・価値比と、
その手番の人間の購入を並べる（診断用）。使い方: python3 human_end_counts.py <human_p2end.json> <人間ログ.jsonl>"""
import json, sys, collections
sys.path.insert(0, __file__.rsplit("/", 1)[0])
from measure_v4_production import hex_distance
COST = {}
for line in open("engine/src/resources/master_data/unit.csv", encoding="utf-8").read().splitlines()[1:]:
    f = line.split(","); COST[f[0]] = int(f[1])
FOOT = {"軽歩兵", "重歩兵"}
AIR = {"戦闘ヘリ", "爆撃機", "軽戦闘機", "重戦闘機", "輸送ヘリ"}
IND = {"ロケットランチャー", "軽自走砲", "重自走砲", "砲台", "対空ミサイル"}
FOREST_Y = 7  # map_42 の森の列（y=7、x=1〜9）
hist = json.load(open(sys.argv[1]))["results"][0]
boards = {h["turn"]: h for h in hist["strategic_history"]}
funds = {m["turn"]: m["p2_funds"] for m in hist["metrics"]}
buys = collections.defaultdict(collections.Counter); cur = None
for l in open(sys.argv[2]):
    e = json.loads(l)
    if e["event"] == "TurnSnapshot": cur = e["turn"], e["player"]
    elif e["event"] == "UnitProduced" and e["player"] == 2: buys[cur[0]][e["unit_type"]] += 1
def cls(u):
    t = u["unit_type"]
    return "歩" if t in FOOT else "空" if t in AIR else "間" if t in IND else "車"
for t in sorted(boards):
    us = boards[t]["units"]
    me = [u for u in us if u["player_id"] == 2]; en = [u for u in us if u["player_id"] == 1]
    c = {p: collections.Counter(cls(u) for u in g) for p, g in ((2, me), (1, en))}
    val = {p: sum(COST[u["unit_type"]] * u["hp"] // 100 for u in g) for p, g in ((2, me), (1, en))}
    # 接敵: 自軍の地上部隊から距離 4 以内（歩兵の移動 3＋攻撃 1）にいる敵の歩兵、距離 5 以内の敵の車両
    ground_me = [u for u in me if cls(u) != "空"]
    near = lambda u, r: any(hex_distance((u["x"], u["y"]), (m["x"], m["y"])) <= r for m in ground_me)
    foot_contact = sum(1 for u in en if cls(u) == "歩" and near(u, 4))
    veh_contact = sum(1 for u in en if cls(u) == "車" and near(u, 7))
    forest = (sum(1 for u in me if u["y"] == FOREST_Y and cls(u) != "空"), sum(1 for u in en if u["y"] == FOREST_Y and cls(u) != "空"))
    print(f"T{t} 資金{funds[t]} 価値比{val[2]/max(val[1],1):.2f} 森 自{forest[0]}/敵{forest[1]} | 自 {dict(c[2])} | 敵 {dict(c[1])} 接敵 歩{foot_contact} 車{veh_contact}")
    print(f"     敵: {dict(collections.Counter(u['unit_type'] for u in en if cls(u)!='歩'))} | 購入 {dict(buys[t])}")
