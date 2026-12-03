"""P2 手番開始の盤面を、人間戦（human_boards.py の boards.json）と通し対局（sweep_rec.py の出力）で並べる（診断用）。

使い方: python3 scripts/map42_analysis/reverse_turn/start_board_compare.py <boards.json> <sweep の games/<版> ディレクトリ> <手番,...>
"""
import glob
import json
import statistics as st
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from breakthrough import dist  # noqa: E402

FOOT = {"軽歩兵", "重歩兵"}
AIR = {"戦闘ヘリ", "爆撃機", "軽戦闘機", "重戦闘機", "輸送ヘリ"}
IND = {"ロケットランチャー", "軽自走砲", "重自走砲", "砲台", "対空ミサイル"}
# 射程（間接部隊が今の位置から撃てる距離）。マスターデータの値（min, max）
RANGE = {"ロケットランチャー": (2, 3), "軽自走砲": (2, 3), "重自走砲": (3, 5), "砲台": (2, 6)}
FOREST_Y = 7


def metrics(units):
    me = [u for u in units if u["player_id"] == 2 and not u.get("transporting_by")]
    en = [u for u in units if u["player_id"] == 1 and not u.get("transporting_by")]
    forest = {u["x"]: u for u in me if u["y"] == FOREST_Y}
    guns = [u for u in me if u["unit_type"] in RANGE]
    in_range = [e for e in en if e["unit_type"] not in AIR and any(
        RANGE[g["unit_type"]][0] <= dist((g["x"], g["y"]), (e["x"], e["y"])) <= RANGE[g["unit_type"]][1] for g in guns)]
    return {
        "敵数": len(en), "敵HP": sum(u["hp"] for u in en), "自軍数": len(me), "自軍HP": sum(u["hp"] for u in me),
        "森の自軍": len(forest), "森の弱(<50)": sum(1 for u in forest.values() if u["hp"] < 50),
        "森の空き": sum(1 for x in range(1, 10) if x not in forest and not any(e["x"] == x and e["y"] == FOREST_Y for e in en)),
        "森の敵": sum(1 for e in en if e["y"] == FOREST_Y), "奥の敵(y<=6)": sum(1 for e in en if e["y"] <= 6),
        "y=8の敵": sum(1 for e in en if e["y"] == 8), "弱い敵(<50)": sum(1 for e in en if e["hp"] < 50),
        "自軍の砲": len(guns), "砲の射程内の敵": len(in_range),
        "敵の歩兵": sum(1 for e in en if e["unit_type"] in FOOT), "敵の車両": sum(1 for e in en if e["unit_type"] not in FOOT | AIR | IND),
        "敵の間接": sum(1 for e in en if e["unit_type"] in IND), "敵の航空": sum(1 for e in en if e["unit_type"] in AIR),
    }


def main():
    boards, games, turns = sys.argv[1], sys.argv[2], [int(t) for t in sys.argv[3].split(",")]
    hb = json.load(open(boards))["p2start"]["results"][0]["strategic_history"]
    human = {h["turn"]: metrics(h["units"]) for h in hb}
    runs = {}
    for f in glob.glob(f"{games}/*/seed*.json"):
        g = json.load(open(f))["results"][0]
        for a in g["action_history"]:
            if a["player_id"] == 2 and a.get("start_units"):
                runs.setdefault(a["turn"], []).append(metrics(a["start_units"]))
    keys = list(human[turns[0]].keys())
    print("項目".ljust(14) + "".join(f"T{t}人間 T{t}V4 ".rjust(16) for t in turns))
    for k in keys:
        print(k.ljust(14) + "".join(f"{human[t][k]:>7} {st.mean(r[k] for r in runs[t]):7.2f}" for t in turns))


if __name__ == "__main__":
    main()
