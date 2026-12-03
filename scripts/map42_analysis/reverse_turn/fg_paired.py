"""通し対局の2つの試験版を、seed ごとの対応のある差で比べる（診断用）。

指標: 勝敗、T14 の敵残存、T8〜T13 平均の敵・自軍、森の自軍・森の敵（自手番の終わり）、P2 の思考時間の平均。
使い方: python3 scripts/map42_analysis/reverse_turn/fg_paired.py <基準の games/版> <比べる games/版>
"""
import glob
import json
import statistics as st
import sys
from pathlib import Path

FOREST_Y = 7


def game_metrics(path):
    game = json.load(open(path, encoding="utf-8"))["results"][0]
    hist = {h["turn"]: h["units"] for h in game["strategic_history"]}

    def count(turn, pred):
        return sum(1 for u in hist.get(turn, []) if not u.get("transporting_by") and pred(u))

    def mean(turns, pred):
        return st.mean(count(t, pred) for t in turns)

    enemy = lambda u: u["player_id"] == 1
    own = lambda u: u["player_id"] == 2
    mid = range(8, 14)
    think = game.get("thinking_times") or {}
    p2 = think.get("p2") or think.get("2") or []
    return {
        "勝ち": int(str(game["result"]).startswith("P2")),
        "T14敵": count(max(hist), enemy),
        "T8-13敵": mean(mid, enemy),
        "T8-13自軍": mean(mid, own),
        "T6-10森の自軍": mean(range(6, 11), lambda u: own(u) and u["y"] == FOREST_Y and 1 <= u["x"] <= 9),
        "T6-10森の敵": mean(range(6, 11), lambda u: enemy(u) and u["y"] == FOREST_Y),
        "思考ms": st.mean(p2) if p2 else 0.0,
    }


def load(directory):
    return {Path(p).stem: game_metrics(p) for p in glob.glob(f"{directory}/**/seed*.json", recursive=True)}


def main():
    base, test = load(sys.argv[1]), load(sys.argv[2])
    seeds = sorted(set(base) & set(test), key=lambda s: int(s[4:]))
    print(f"{len(seeds)} seeds")
    for key in base[seeds[0]]:
        diffs = [test[s][key] - base[s][key] for s in seeds]
        sd = st.stdev(diffs) / len(diffs) ** 0.5 if len(diffs) > 1 else 0.0
        better = sum(d > 0 for d in diffs)
        worse = sum(d < 0 for d in diffs)
        print(f"{key:12} 基準 {st.mean(base[s][key] for s in seeds):8.2f} 試験 {st.mean(test[s][key] for s in seeds):8.2f}"
              f"  差 {st.mean(diffs):+7.2f} ±{sd:.2f}  (+{better}/-{worse})")


if __name__ == "__main__":
    main()
