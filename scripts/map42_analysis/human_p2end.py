"""人間ログの「P2 が移動・攻撃を終えて生産する直前の盤面」を、branch_sim の place_snapshot が読む形にする（診断用）。

人間は各手番の最後にまとめて生産する（ログの UnitProduced は手番の末尾）。生産の判断を比べるには、手番の始めの盤面
（`human_p2start.py`）ではなく、この盤面を使う。
盤面 = 次の P1 手番開始時の TurnSnapshot から、その手番に P2 が生産した部隊を除いたもの。資金は P2 手番開始時の値
（生産より前に資金は使わない）。敵（P1）の HP は次の手番開始時の補給・修理を含むことがある。

出力 {"results":[{"strategic_history":[{turn, units, properties}], "metrics":[{turn, p1_funds, p2_funds}]}]}
使い方: python3 human_p2end.py <人間ログ.jsonl> <出力.json>
"""
import json, sys
sys.path.insert(0, __file__.rsplit("/", 1)[0])
import breakthrough as b
TERRAIN_EN = {"首都": "Capital", "都市": "City", "工場": "Factory", "空港": "Airport", "港": "Port"}
durability = {r["名前"]: int(r["耐久度"] or 0) for r in b.land.values()}
es = [json.loads(l) for l in open(sys.argv[1], encoding="utf-8")]
cap = {}
cur = None
start_funds = {}
produced = {}  # 手番 -> その手番に P2 が生産した entity
hist, metrics = [], []
for e in es:
    if e["event"] == "PropertyCaptureProgressed":
        if e.get("completed"):
            cap.pop((e["x"], e["y"]), None)
        else:
            cap[(e["x"], e["y"])] = e["remaining_capture_points"]
    elif e["event"] == "PropertyCaptured":
        cap.pop((e["x"], e["y"]), None)
    elif e["event"] == "UnitProduced" and e["player"] == 2:
        produced.setdefault(cur[0], set()).add(e["entity"])
    elif e["event"] == "TurnSnapshot":
        cur = (e["turn"], e["player"])
        if e["player"] == 2:
            start_funds[e["turn"]] = dict(map(tuple, e["players_funds"]))
        elif e["turn"] - 1 in start_funds:
            # 直前の P2 手番（turn-1）の生産直前の盤面
            t = e["turn"] - 1
            skip = produced.get(t, set())
            units = [{"unit_id": u["entity_index"], "player_id": u["player"], "x": u["x"], "y": u["y"],
                      "unit_type": b.EN2JA[u["unit_type"]], "hp": u["hp"], "transporting_by": None}
                     for u in e["units"] if not (u["player"] == 2 and u["entity_index"] in skip)]
            props = [{"x": p["x"], "y": p["y"], "owner": p["owner"],
                      "capture_points": cap.get((p["x"], p["y"]), durability[b.terrain[(p["x"], p["y"])]]),
                      "terrain": TERRAIN_EN.get(b.terrain[(p["x"], p["y"])], b.terrain[(p["x"], p["y"])])}
                     for p in e["properties"]]
            f = start_funds[t]
            hist.append({"turn": t, "units": units, "properties": props})
            metrics.append({"turn": t, "p1_funds": f[1], "p2_funds": f[2]})
json.dump({"results": [{"strategic_history": hist, "metrics": metrics}]}, open(sys.argv[2], "w"))
print(len(hist), "boards")
