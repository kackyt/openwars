"""2つの変種の同じ条件の対局を並べ、行動履歴が最初に分かれた命令を示す。

「どの判断が結果を変えたか」を調べる起点に使う。最初の差が生産命令なら生産側、移動・攻撃なら
行動側の判断が先に変わっている（その後の差は連鎖なので、原因の切り分けには最初の差だけを見る）。
同一性の厳密な検査（全履歴・状態契約）は scripts/compare_action_histories.py を使う（未追跡の作業環境ファイル）。

使用例（リポジトリ直下から）:

    python <このファイル> --base base=.tmp/cmp/sweep@main --cand cand=.tmp/cmp/sweep@branch --map map_20
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from sweep_common import fail, load_games, parse_input, subject_side  # noqa: E402


def key(game: dict) -> tuple:
    return game["map"], game["p1"], game["p2"], game["seed"], game.get("repeat", 0)


def first_difference(a: list[dict], b: list[dict]) -> tuple | None:
    """(ラウンド, 陣営, 何番目の命令, 基準の命令, 候補の命令)。同一なら None。"""
    for ra, rb in zip(a, b):
        if ra == rb:
            continue
        acts_a, acts_b = ra.get("actions", []), rb.get("actions", [])
        for i, (x, y) in enumerate(zip(acts_a, acts_b)):
            if x != y:
                return ra["round"], ra["player_id"], i, x, y
        i = min(len(acts_a), len(acts_b))
        return ra["round"], ra["player_id"], i, (acts_a[i:i + 1] or ["(なし)"])[0], (acts_b[i:i + 1] or ["(なし)"])[0]
    if len(a) != len(b):
        return "長さ", None, None, len(a), len(b)
    return None


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--base", required=True, help="名前=DIR[@変種]")
    ap.add_argument("--cand", required=True, help="名前=DIR[@変種]")
    ap.add_argument("--map", help="対象マップ（省略時は全マップ）")
    args = ap.parse_args()
    (_, broot, bvar), (_, croot, cvar) = parse_input(args.base), parse_input(args.cand)
    base = {key(g): g for g in load_games(broot, bvar) if not args.map or g["map"] == args.map}
    cand = {key(g): g for g in load_games(croot, cvar) if not args.map or g["map"] == args.map}
    if base.keys() != cand.keys():
        fail(f"対局条件の集合が違う: 基準のみ {sorted(base.keys() - cand.keys())} / 候補のみ {sorted(cand.keys() - base.keys())}")
    for k in sorted(base):
        b, c = base[k], cand[k]
        side = "先手" if subject_side(b) == 1 else "後手"
        diff = first_difference(b["action_history"], c["action_history"])
        head = f"{k[0]} {side} seed{k[3]}: {b['result']} {b['turns']}T -> {c['result']} {c['turns']}T"
        if diff is None:
            print(f"{head} / 行動履歴は同一")
        else:
            rnd, player, index, x, y = diff
            print(f"{head} / 最初の差 R{rnd} P{player} 命令#{index}\n    基準: {x}\n    候補: {y}")


if __name__ == "__main__":
    main()
