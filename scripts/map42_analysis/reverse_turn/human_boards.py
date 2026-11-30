"""人間ログから、手番ごとの盤面と P2 の命令を、部隊ごとに一意な ID で書き出す（診断用）。

人間ログの `entity` は撃破・合流で空いた番号が再利用されるので、そのままでは別の部隊が同じ ID になる。
ここでは生産（UnitProduced）ごとに新しい ID を振り、手番をまたいで同じ部隊を同じ ID で追えるようにする。
V200 を前の手番で温めてから敵の手番を指させる `engine/tests/enemy_turn_probe.rs` の入力。

使い方: python -X utf8 scripts/map42_analysis/reverse_turn/human_boards.py <人間ログ.jsonl> <出力.json>
出力: {"p1start": 盤面ログ, "p2start": 盤面ログ, "orders": {手番: [命令]}, "purchases": {手番: [[x, y, 兵種（マスターデータの名前）]]}}
  盤面ログは branch_sim の形式（strategic_history / metrics）。turn=t が T t の P1/P2 手番開始時。
  命令は {"kind": "attack"|"wait"|"capture"|"merge", "actor": ID, "to": [x, y], "target": ID}。
"""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import breakthrough as b  # noqa: E402

TERRAIN_EN = {"首都": "Capital", "都市": "City", "工場": "Factory", "空港": "Airport", "港": "Port"}
durability = {r["名前"]: int(r["耐久度"] or 0) for r in b.land.values()}


def main(src, dst):
    events = [json.loads(line) for line in open(src, encoding="utf-8")]
    uid = {}  # ログの entity → 一意な ID
    next_uid = [1]

    def new_uid(entity):
        uid[entity] = next_uid[0]
        next_uid[0] += 1
        return uid[entity]

    def current(entity):
        return uid[entity] if entity in uid else new_uid(entity)

    capture = {}
    boards = {1: ([], []), 2: ([], [])}
    orders, purchases = {}, {}
    pending = None
    for e in events:
        kind = e["event"]
        if kind == "UnitProduced":
            new_uid(e["entity"])
            if e["player"] == 2:
                purchases.setdefault(str(e["turn"]), []).append([e["x"], e["y"], b.EN2JA[e["unit_type"]]])
        elif kind == "PropertyCaptureProgressed":
            # 占領完了は PropertyCaptured の後に「残り0」で出る。エンジンは完了で残りを最大に戻すので記録しない
            if e.get("completed"):
                capture.pop((e["x"], e["y"]), None)
            else:
                capture[(e["x"], e["y"])] = e["remaining_capture_points"]
        elif kind == "PropertyCaptured":
            capture.pop((e["x"], e["y"]), None)
        elif kind == "TurnSnapshot":
            t, p = e["turn"], e["player"]
            units = [{"unit_id": current(u["entity_index"]), "player_id": u["player"], "x": u["x"], "y": u["y"],
                      "unit_type": b.EN2JA[u["unit_type"]], "hp": u["hp"], "transporting_by": None} for u in e["units"]]
            props = [{"x": q["x"], "y": q["y"], "owner": q["owner"],
                      "capture_points": capture.get((q["x"], q["y"]), durability[b.terrain[(q["x"], q["y"])]]),
                      "terrain": TERRAIN_EN.get(b.terrain[(q["x"], q["y"])], b.terrain[(q["x"], q["y"])])}
                     for q in e["properties"]]
            funds = dict(map(tuple, e["players_funds"]))
            history, metrics = boards[p]
            history.append({"turn": t, "units": units, "properties": props})
            metrics.append({"turn": t, "p1_funds": funds[1], "p2_funds": funds[2]})
        # P2 の命令: UnitMoved と直後の結果イベントの組（human_turn_replay.rs と同じ復元）
        if e.get("player") == 2:
            t = str(e["turn"])
            if kind == "UnitMoved":
                pending = (current(e["entity"]), e["to"])
            elif pending and kind == "UnitAttacked":
                orders.setdefault(t, []).append(
                    {"kind": "attack", "actor": pending[0], "to": pending[1], "target": current(e["defender"])})
                pending = None
            elif pending and kind == "UnitWaited":
                orders.setdefault(t, []).append({"kind": "wait", "actor": pending[0], "to": pending[1]})
                pending = None
            elif pending and kind in ("PropertyCaptureProgressed", "PropertyCaptured"):
                orders.setdefault(t, []).append({"kind": "capture", "actor": pending[0], "to": pending[1]})
                pending = None
            elif pending and kind == "UnitMerged":
                orders.setdefault(t, []).append(
                    {"kind": "merge", "actor": pending[0], "to": pending[1], "target": current(e["target"])})
                pending = None
        # 撃破・合流で消えた部隊の番号は、次の生産で新しい ID になる
        if kind == "UnitDestroyed":
            uid.pop(e["entity"], None)
        elif kind == "UnitMerged":
            uid.pop(e["source"], None)
    out = {
        f"p{p}start": {"results": [{"strategic_history": h, "metrics": m}]} for p, (h, m) in boards.items()
    }
    out.update(orders=orders, purchases=purchases)
    json.dump(out, open(dst, "w"), ensure_ascii=False)
    print({p: len(h) for p, (h, _) in boards.items()}, "boards,", sum(map(len, orders.values())), "orders")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
