"""運ぶ砲（砲台など）を降ろした手番に、前衛が砲の前に出ていたかと、直後に直接攻撃を受けたかを数える。

使用例（リポジトリ直下から。同一sweepの2変種を比較）:

    python <このファイル> --input base=.tmp/cmp/sweep@main --input cand=.tmp/cmp/sweep@branch \\
        --until 20 --periods 1-7,8-10,11-20 --csv .tmp/cmp/gun_drops.csv

判定（評価対象=metadata.subject の側）:
- 降車: invasion_events の unit_unloaded（積荷が運ぶ砲）。手番 T の降車を数える。
- 盤面: strategic_history の turn==T（ラウンド末＝P2手番の後）。評価対象が後手なら自軍手番の直後、
  先手なら敵が1手番動いた後の盤面になる（先手は前衛の有無が敵の行動で変わりうる。表に明記する）。
  自軍手番の直後を厳密に見たいときは、分岐シミュレーターで両手番の盤面を記録して使う
  （references/analysis-recipes.md の「手番途中の盤面」）。
- 前衛あり: 砲から2マス以内に自軍の地上直接戦闘部隊がいて、最も近い敵の地上直接戦闘部隊に、
  砲より近い（砲と敵の間に立っている）。積載中の部隊は数えない。
- 被弾: 降車直後の敵手番（先手なら同じラウンド T、後手なら T+1）に、敵の地上直接戦闘部隊から
  その砲が攻撃された（unit_attacked の defender_id）。間接攻撃は数えない。
- 盤面に砲が見えない（撃破・再搭載）ときは `位置不明` に数え、前衛判定から外す。
"""

from __future__ import annotations

import argparse
import csv
import sys
from collections import defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from sweep_common import (  # noqa: E402
    UnitClasses, distance, fail, find_repo_root, load_games, mean_pstd, parse_input, subject_side,
)

SCREEN_DISTANCE = 2  # 前衛とみなす砲からの距離（foot_plan.rs の FRONT_SCREEN_DISTANCE と同じ）


def parse_periods(raw: str) -> list[tuple[int, int]]:
    periods = []
    for part in raw.split(","):
        lo, _, hi = part.partition("-")
        periods.append((int(lo), int(hi or lo)))
    return periods


def audit_game(game: dict, classes: UnitClasses, until: int) -> tuple[list[dict], dict]:
    """1局の降車ごとの判定行と、局全体の集計（被弾回数・射撃回数）を返す。"""
    side = subject_side(game)
    grid = game.get("grid_type", "hex")
    snaps = {s["turn"]: s for s in game["strategic_history"]}
    events = game["invasion_events"]
    rows = []
    for ev in events:
        if not (ev["type"] == "unit_unloaded" and ev["player_id"] == side
                and ev["unit_type"] in classes.ferried_gun and ev["turn"] <= until):
            continue
        t, gun_id = ev["turn"], ev["cargo_id"]
        snap = snaps.get(t)
        row = {"turn": t, "gun_id": gun_id, "x": ev["x"], "y": ev["y"], "located": False,
               "enemy_gap": None, "screened": False, "screen_types": "", "hit": False}
        attack_turn = t if side == 1 else t + 1
        row["hit"] = any(
            a["type"] == "unit_attacked" and a.get("defender_id") == gun_id
            and a["player_id"] != side and a["turn"] == attack_turn
            and a.get("attacker_unit_type") in classes.direct_ground
            for a in events
        )
        units = [u for u in (snap or {}).get("units", []) if not u.get("transporting_by")]
        gun = next((u for u in units if u["unit_id"] == gun_id), None)
        if gun is not None:
            row["located"] = True
            gpos = (gun["x"], gun["y"])
            enemies = [u for u in units if u["player_id"] != side and u["unit_type"] in classes.direct_ground]
            if enemies:
                gap = min(distance(grid, gpos, (e["x"], e["y"])) for e in enemies)
                nearest = [e for e in enemies if distance(grid, gpos, (e["x"], e["y"])) == gap]
                front = [
                    u for u in units
                    if u["player_id"] == side and u["unit_type"] in classes.direct_ground
                    and distance(grid, gpos, (u["x"], u["y"])) <= SCREEN_DISTANCE
                    and any(distance(grid, (u["x"], u["y"]), (e["x"], e["y"])) < gap for e in nearest)
                ]
                row.update(enemy_gap=gap, screened=bool(front),
                           screen_types="/".join(sorted({u["unit_type"] for u in front})))
        rows.append(row)
    totals = {
        "gun_hits": sum(
            1 for a in events
            if a["type"] == "unit_attacked" and a["player_id"] != side and a["turn"] <= until
            and a.get("defender_unit_type") in classes.ferried_gun
            and a.get("attacker_unit_type") in classes.direct_ground
        ),
        "gun_shots": sum(
            1 for a in events
            if a["type"] == "unit_attacked" and a["player_id"] == side and a["turn"] <= until
            and a.get("attacker_unit_type") in classes.ferried_gun
        ),
    }
    return rows, totals


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--input", action="append", required=True, help="名前=DIR[@変種]（複数可）")
    ap.add_argument("--until", type=int, default=20, help="集計する最後の手番")
    ap.add_argument("--periods", default="1-10,11-20", help="降車を分ける手番区間")
    ap.add_argument("--csv", help="降車1件1行の出力先（既存なら停止）")
    args = ap.parse_args()
    classes = UnitClasses(find_repo_root())
    periods = parse_periods(args.periods)
    all_rows = []
    print("前衛あり=砲から2マス以内で最寄りの敵直接部隊より前に立つ自軍の地上直接部隊。"
          "先手の盤面は敵手番の後（docstring参照）。値は局間の平均±母標準偏差。")
    for raw in args.input:
        label, root, variant = parse_input(raw)
        groups = defaultdict(list)
        for game in load_games(root, variant):
            rows, totals = audit_game(game, classes, args.until)
            side = "先手" if subject_side(game) == 1 else "後手"
            groups[(game["map"], side)].append((game, rows, totals))
            for r in rows:
                all_rows.append({"label": label, "map": game["map"], "side": side, "seed": game["seed"], **r})
        for (map_name, side), items in sorted(groups.items()):
            print(f"\n## {label} / {map_name} / {side}（{len(items)}局）")
            print(f"- T{args.until}まで: 砲への敵直接攻撃 {mean_pstd([t['gun_hits'] for _, _, t in items])}"
                  f"、砲の射撃 {mean_pstd([t['gun_shots'] for _, _, t in items])}")
            print("| 区間 | 降車 | 位置不明 | 前衛あり | 前衛ありの降車率 | 直後に被弾 | 前衛の兵種 |")
            print("|---|---:|---:|---:|---:|---:|---|")
            for lo, hi in periods:
                sel = [r for _, rows, _ in items for r in rows if lo <= r["turn"] <= hi]
                located = [r for r in sel if r["located"]]
                screened = sum(r["screened"] for r in located)
                kinds = defaultdict(int)
                for r in located:
                    for k in filter(None, r["screen_types"].split("/")):
                        kinds[k] += 1
                rate = f"{screened / len(located):.0%}" if located else "-"
                print(f"| T{lo}-{hi} | {len(sel)} | {len(sel) - len(located)} | {screened} | {rate} | "
                      f"{sum(r['hit'] for r in sel)} | {dict(kinds)} |")
    if args.csv:
        out = Path(args.csv)
        if out.exists():
            fail(f"{out} は既にある（上書きしない）")
        out.parent.mkdir(parents=True, exist_ok=True)
        with out.open("w", encoding="utf-8-sig", newline="") as f:
            w = csv.DictWriter(f, fieldnames=list(all_rows[0]) if all_rows else ["label"])
            w.writeheader()
            w.writerows(all_rows)


if __name__ == "__main__":
    main()
