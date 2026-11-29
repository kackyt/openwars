"""人間ログ（jsonl）を、branch_sim が読む sweep 形式（strategic_history / metrics）に変換する（診断用）。

strategic_history[t] = ラウンド t の終わり（P2 手番の終了時）の盤面。
  ユニット位置・HP はイベント（Produced/Moved/Attacked/Destroyed/Merged）の再生で求める。
  所有者は次ラウンドの P1 手番開始スナップショット、占領残りは CaptureProgressed から。
metrics[t].pN_funds = ラウンド t の終わりの資金。P1 は手番開始資金から手番中の生産額を引いて求める。
"""
import json, sys
sys.path.insert(0, __file__.rsplit("/", 1)[0])
import breakthrough as b

TERRAIN_EN = {"首都": "Capital", "都市": "City", "工場": "Factory", "空港": "Airport", "港": "Port"}
income = {r["名前"]: int(r["収入"] or 0) for r in b.land.values()}
durability = {r["名前"]: int(r["耐久度"] or 0) for r in b.land.values()}

es = [json.loads(l) for l in open(sys.argv[1], encoding="utf-8")]
units, cap = {}, {}
history, metrics = [], []
snaps = {(e["turn"], e["player"]): e for e in es if e["event"] == "TurnSnapshot"}


def flush(t):
    s1 = snaps.get((t + 1, 1))
    if not s1:
        return
    props = []
    for p in s1["properties"]:
        q = (p["x"], p["y"])
        name = b.terrain[q]
        props.append({"x": p["x"], "y": p["y"], "owner": p["owner"],
                      "capture_points": cap.get(q, durability[name]), "terrain": TERRAIN_EN.get(name, name)})
    funds = dict(map(tuple, s1["players_funds"]))
    # P1 はその手番開始時の資金から、手番中の生産額を引く（開始時の収入・修理費は含み済み）
    start1 = dict(map(tuple, snaps[(t, 1)]["players_funds"]))[1]
    inc1 = funds[1] - (start1 - spent.get((t, 1), 0))
    history.append({"turn": t, "units": [dict(u) for u in units.values()], "properties": props})
    metrics.append({"turn": t, "p1_funds": funds[1] - inc1, "p2_funds": funds[2]})


cur_turn = None
spent = {}
for e in es:
    if e["event"] == "UnitProduced":
        key = (e["turn"], e["player"])
        spent[key] = spent.get(key, 0) + int(b.units_md[b.EN2JA[e["unit_type"]]]["コスト"])
for e in es:
    k = e["event"]
    if k == "TurnSnapshot" and e["player"] == 1 and cur_turn is not None:
        flush(cur_turn)
    if k == "TurnSnapshot":
        cur_turn = e["turn"]
        if e["player"] == 1:
            # P1 手番開始時の盤面で位置・HP を補正（初期配置や回復を取り込む）
            units = {u["entity_index"]: {"unit_id": u["entity_index"], "player_id": u["player"], "x": u["x"], "y": u["y"],
                                          "unit_type": b.EN2JA[u["unit_type"]], "hp": u["hp"], "transporting_by": None}
                     for u in e["units"]}
    elif k == "UnitProduced":
        units[e["entity"]] = {"unit_id": e["entity"], "player_id": e["player"], "x": e["x"], "y": e["y"],
                              "unit_type": b.EN2JA[e["unit_type"]], "hp": 100, "transporting_by": None}
    elif k == "UnitMoved" and e["entity"] in units:
        units[e["entity"]]["x"], units[e["entity"]]["y"] = e["to"]
    elif k == "UnitAttacked":
        if e["attacker"] in units:
            units[e["attacker"]]["hp"] = e["attacker_hp_after"]
        if e["defender"] in units:
            units[e["defender"]]["hp"] = e["defender_hp_after"]
    elif k == "UnitDestroyed":
        units.pop(e["entity"], None)
    elif k == "UnitMerged":
        src = units.pop(e["source"], None)
        if src and e["target"] in units:
            units[e["target"]]["hp"] = min(100, units[e["target"]]["hp"] + src["hp"])
    elif k == "PropertyCaptureProgressed":
        cap[(e["x"], e["y"])] = e["remaining_capture_points"]
    elif k == "PropertyCaptured":
        cap.pop((e["x"], e["y"]), None)
json.dump({"results": [{"strategic_history": history, "metrics": metrics}]}, open(sys.argv[2], "w"))
print(len(history), "rounds;", [(m["turn"], m["p1_funds"], m["p2_funds"]) for m in metrics[-4:]])
