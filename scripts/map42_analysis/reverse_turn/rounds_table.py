"""enemy_turn.py の `--extra-rounds` の出力から、各手番の終わりの森の列（y=7）と敵・自軍を seed 平均で並べる（診断用）。

使い方: python3 scripts/map42_analysis/reverse_turn/rounds_table.py <開始手番> <出力 txt>...
"""
import json
import statistics as st
import sys

FOREST_Y = 7


def board_metrics(units):
    """1盤面の指標。units は [ID, 陣営, 兵種, x, y, HP] の列。"""
    own = [u for u in units if u[1] == 2]
    foe = [u for u in units if u[1] == 1]
    return {
        "自軍数": len(own),
        "自軍HP": sum(u[5] for u in own),
        "敵数": len(foe),
        "敵HP": sum(u[5] for u in foe),
        "森の自軍": sum(1 for u in own if u[4] == FOREST_Y and 1 <= u[3] <= 9),
        "森の敵": sum(1 for u in foe if u[4] == FOREST_Y),
        "奥の敵": sum(1 for u in foe if u[4] < FOREST_Y),
    }


def stages(d, start):
    """各手番の終わりの盤面に名前を付けて返す。"""
    out = [(f"T{start}自", d["after_p2"]), (f"T{start}敵", d["after_p1"])]
    for i, r in enumerate(d.get("rounds", []), 1):
        out += [(f"T{start + i}自", r["after_p2"]), (f"T{start + i}敵", r["after_p1"])]
    return out


def main():
    start = int(sys.argv[1])
    for path in sys.argv[2:]:
        rows = [json.loads(line[6:]) for line in open(path, encoding="utf-8") if line.startswith("PROBE ")]
        per = [stages(d, start) for d in rows]
        names = [n for n, _ in per[0]]
        keys = list(board_metrics([]).keys())
        print(f"== {path}（{len(rows)} 件）")
        print("".ljust(8) + "".join(n.rjust(9) for n in names))
        for k in keys:
            vals = [st.mean(board_metrics(p[i][1])[k] for p in per) for i in range(len(names))]
            print(k.ljust(8) + "".join(f"{v:9.1f}" for v in vals))


if __name__ == "__main__":
    main()
