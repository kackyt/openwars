"""通し対局の記録（sweep_rec.py の seed*.json）から、enemy_turn_probe が読む盤面ファイルを作る（診断用）。

V4 自身が作った盤面で、1手番（＋敵手番）のプローブや判断ログを取るために使う。命令・購入列は空。
使い方: python3 scripts/map42_analysis/reverse_turn/fg_boards.py <seed*.json> <出力 json>
"""
import json
import sys


def history(game, player):
    """その陣営の手番開始の盤面（部隊・拠点）を手番ごとに並べる。"""
    return [
        {"turn": e["turn"], "units": e["start_units"], "properties": e["start_properties"]}
        for e in game["action_history"]
        if e["player_id"] == player
    ]


def main():
    game = json.load(open(sys.argv[1], encoding="utf-8"))["results"][0]
    metrics = [{"turn": m["turn"], "p1_funds": m["p1_funds"], "p2_funds": m["p2_funds"]} for m in game["metrics"]]
    boards = {
        side: {"results": [{"strategic_history": history(game, player), "metrics": metrics}]}
        for side, player in (("p1start", 1), ("p2start", 2))
    }
    boards.update({"orders": {}, "purchases": {}})
    json.dump(boards, open(sys.argv[2], "w", encoding="utf-8"), ensure_ascii=False)


if __name__ == "__main__":
    main()
