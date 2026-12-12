"""実際の生産（invasion_events の unit_produced）を手番・兵種ごとに並べ、変種間で比べる。

生産計画のログではなく、盤面に出た部隊だけを数える（購入失敗・施設変更の影響を含む結果）。

使用例（リポジトリ直下から）:

    python <このファイル> --input base=.tmp/cmp/sweep@main --input cand=.tmp/cmp/sweep@branch \\
        --map map_20 --until 12 --side subject

出力:
- 手番ごとの兵種別の生産数（局間の平均）。全局で同じ購入なら `=` を付ける（資金端数で毎局同じ買い方を
  しているかの手がかり。同じでも「戦況から必要と判断した」証拠にはならない）。
- 累積の生産数と生産額（T5刻み、平均±母標準偏差）。
"""

from __future__ import annotations

import argparse
import sys
from collections import Counter, defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from sweep_common import (  # noqa: E402
    UnitClasses, find_repo_root, load_games, mean_pstd, parse_input, subject_side,
)


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--input", action="append", required=True, help="名前=DIR[@変種]（複数可）")
    ap.add_argument("--map", help="対象マップ（省略時は全マップ）")
    ap.add_argument("--until", type=int, default=12)
    ap.add_argument("--side", choices=("subject", "enemy"), default="subject",
                    help="評価対象の側か、その相手の側か")
    args = ap.parse_args()
    classes = UnitClasses(find_repo_root())
    for raw in args.input:
        label, root, variant = parse_input(raw)
        groups = defaultdict(list)
        for game in load_games(root, variant):
            if args.map and game["map"] != args.map:
                continue
            me = subject_side(game)
            player = me if args.side == "subject" else 3 - me
            per_turn = defaultdict(Counter)
            for ev in game["invasion_events"]:
                if ev["type"] == "unit_produced" and ev["player_id"] == player and ev["turn"] <= args.until:
                    per_turn[ev["turn"]][ev["unit_type"]] += 1
            groups[(game["map"], "先手" if me == 1 else "後手")].append(per_turn)
        for (map_name, side), games in sorted(groups.items()):
            print(f"\n## {label} / {map_name} / 評価対象{side}・{args.side}側の生産（{len(games)}局）")
            for t in range(1, args.until + 1):
                kinds = sorted({k for g in games for k in g[t]})
                same = all(g[t] == games[0][t] for g in games)
                cells = [f"{k} {sum(g[t][k] for g in games) / len(games):.2f}" for k in kinds]
                print(f"T{t:>2}{' =' if same else '  '} " + ("、".join(cells) or "なし"))
            for t in range(5, args.until + 1, 5):
                counts = [sum(sum(g[s].values()) for s in range(1, t + 1)) for g in games]
                costs = [sum(classes.cost.get(k, 0) * n for s in range(1, t + 1) for k, n in g[s].items())
                         for g in games]
                print(f"累積T{t}: 部隊数 {mean_pstd(counts)}、生産額 {mean_pstd(costs)}")


if __name__ == "__main__":
    main()
