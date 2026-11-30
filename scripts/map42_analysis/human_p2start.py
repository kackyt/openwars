"""人間ログの「P2 手番開始時の盤面」（TurnSnapshot player=2）を、branch_sim の place_snapshot が読む形にする（診断用）。

出力 {"results":[{"strategic_history":[{turn, units, properties}], "metrics":[{turn, p1_funds, p2_funds}]}]}
  turn=t の盤面 = 人間戦の T t の P2 手番開始時（敵の手番の直後、収入・修理の後）。
"""
import json, sys
sys.path.insert(0, __file__.rsplit("/", 1)[0])
import breakthrough as b
TERRAIN_EN = {"首都": "Capital", "都市": "City", "工場": "Factory", "空港": "Airport", "港": "Port"}
durability = {r["名前"]: int(r["耐久度"] or 0) for r in b.land.values()}
es = [json.loads(l) for l in open(sys.argv[1], encoding="utf-8")]
cap = {}
hist, metrics = [], []
for e in es:
    if e["event"] == "PropertyCaptureProgressed":
        # 占領完了は PropertyCaptured の後に「残り0」で出る。エンジンは完了で残りを最大に戻すので記録しない
        if e.get("completed"):
            cap.pop((e["x"], e["y"]), None)
        else:
            cap[(e["x"], e["y"])] = e["remaining_capture_points"]
    elif e["event"] == "PropertyCaptured":
        cap.pop((e["x"], e["y"]), None)
    elif e["event"] == "TurnSnapshot" and e["player"] == 2:
        t = e["turn"]
        units = [{"unit_id": u["entity_index"], "player_id": u["player"], "x": u["x"], "y": u["y"],
                  "unit_type": b.EN2JA[u["unit_type"]], "hp": u["hp"], "transporting_by": None} for u in e["units"]]
        props = [{"x": p["x"], "y": p["y"], "owner": p["owner"],
                  "capture_points": cap.get((p["x"], p["y"]), durability[b.terrain[(p["x"], p["y"])]]),
                  "terrain": TERRAIN_EN.get(b.terrain[(p["x"], p["y"])], b.terrain[(p["x"], p["y"])])} for p in e["properties"]]
        f = dict(map(tuple, e["players_funds"]))
        hist.append({"turn": t, "units": units, "properties": props})
        metrics.append({"turn": t, "p1_funds": f[1], "p2_funds": f[2]})
json.dump({"results": [{"strategic_history": hist, "metrics": metrics}]}, open(sys.argv[2], "w"))
print(len(hist), "boards")
