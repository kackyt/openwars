"""run_matchup_sweep.py の結果ディレクトリから、マップ×先後×時点の平均・母標準偏差を集計する。

使用例（同一sweepの main と branch 変種を比較）:

    python <このファイル> \\
        --input main=.tmp/cmp/sweep@main --input branch=.tmp/cmp/sweep@branch \\
        --out-dir .tmp/cmp/aggregate --expected-games 64 \\
        --expected-maps map_17,map_20 --expected-seeds 1-4 --max-turns 50

入力: 各 `--input 名前=結果ディレクトリ` または `名前=結果ディレクトリ@変種`
      （後者は同一sweepの games/<変種>/ だけを読む。例: main=.tmp/sweep@main）（`games/<変種>/<条件>/seed<N>.json` を読む）。
      結果ディレクトリは run_matchup_sweep.py の `--out-dir` そのもの。
出力: `<out-dir>/aggregate.json`（全数値）, `aggregate.md`（表）, `games.csv`（1局1行）,
      `snapshots.csv`（局×時点の元データ）。

定義（すべて評価対象=metadata.subject の視点。自軍=subject、敵=相手AI）:
- 先後: subject が P1 なら「先手」、P2 なら「後手」。subject が両側にいる局は異常として停止。
- 時点Tの盤面: 結果の strategic_history[turn==T]。通常は「ラウンドTでP1とP2の双方が行動した後」。
  例外: 決着したラウンドは手番の途中の盤面（eval_matchup.py の決着時処理）。P1が決着させた
  ラウンドではP2は行動していない。この終局スナップは T==終局ラウンド のときだけ含め、
  「終局途中(mid_terminal)」として n を分けて表示する（完了ラウンドのみの統計も併記）。
- 終局後の時点（T > 終局ラウンド）は欠損。最終状態を持ち越さない。n を併記する。
- 拠点数: properties の owner が自軍/敵のもの（中立は除く）。
- ユニット個体数: units のうち hp>0 の個体。輸送ユニットの積載中の個体も
  独立した個体として数える（units に載っていれば1個体、cargo_ids だけにある個体は
  units に無い場合に限り追加で数える）。積載数と hp<=0 の個体数は別列で出す。
- 思考時間: thinking_times[player] の手番ごとのミリ秒。局ごとに subject と敵の平均・最大を出し、
  局間の平均・母標準偏差を取る。
- 母標準偏差は n で割る pstdev。n=0 は欠損、n=1 は 0.0。
"""

from __future__ import annotations

import argparse
import csv
import json
import math
import re
import sys
from collections import defaultdict
from pathlib import Path

TIMEPOINTS = (10, 20, 30, 40, 50)


def fail(message: str) -> None:
    """検証失敗は集計せず即停止する（欠損を黙って無視しない）。"""
    print(f"ERROR: {message}", file=sys.stderr)
    sys.exit(2)


def mean_pstd(values: list[float]) -> dict:
    """平均と母標準偏差。空は None。"""
    n = len(values)
    if n == 0:
        return {"n": 0, "mean": None, "pstdev": None}
    mean = sum(values) / n
    var = sum((v - mean) ** 2 for v in values) / n
    return {"n": n, "mean": mean, "pstdev": math.sqrt(var)}


def parse_seeds(raw: str) -> set[int]:
    """`101-112` や `1,2,5-7` を集合にする。"""
    seeds: set[int] = set()
    for part in raw.split(","):
        part = part.strip()
        m = re.fullmatch(r"(\d+)-(\d+)", part)
        if m:
            seeds.update(range(int(m.group(1)), int(m.group(2)) + 1))
        elif part.isdigit():
            seeds.add(int(part))
        else:
            fail(f"--expected-seeds の書式が不正: {part}")
    return seeds


def side_state(snapshot: dict, player: int) -> dict:
    """スナップショットから指定プレイヤーの拠点数・個体数・積載数を数える。"""
    props = sum(1 for p in snapshot["properties"] if p.get("owner") == player)
    listed = [u for u in snapshot["units"] if u.get("player_id") == player]
    live = [u for u in listed if u.get("hp", 0) > 0]
    dead = len(listed) - len(live)
    live_ids = {u["unit_id"] for u in live}
    # 積載された個体が units に載っていないときだけ追加で数える（二重計上を避ける）。
    listed_ids = {u["unit_id"] for u in snapshot["units"]}
    extra = {
        cid
        for u in live
        for cid in u.get("cargo_ids", [])
        if cid not in listed_ids
    }
    cargo = sum(1 for u in live if u.get("transporting_by") is not None) + len(extra)
    return {
        "props": props,
        "units": len(live_ids) + len(extra),
        "cargo": cargo,
        "hp0_units": dead,
        "extra_cargo_not_listed": len(extra),
    }


def load_game(path: Path, label: str) -> dict:
    """1局のJSONを読み、構造を厳密に検証して1局分の行にする。"""
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except Exception as exc:  # noqa: BLE001 - 読めないファイルは理由つきで停止
        fail(f"{path}: 読込失敗 {exc}")
    results = data.get("results")
    if not isinstance(results, list) or len(results) != 1:
        fail(f"{path}: results が1件ではない")
    r = results[0]
    meta = data.get("metadata", {})
    if r.get("error"):
        fail(f"{path}: 対局エラー {r['error']}")
    for key in ("result", "turns", "seed", "map", "p1", "p2", "strategic_history", "metrics", "thinking_times"):
        if key not in r:
            fail(f"{path}: キー {key} が無い")
    subject = meta.get("subject")
    if r["p1"] == r["p2"] or subject not in (r["p1"], r["p2"]):
        fail(f"{path}: subject={subject} が p1={r['p1']}/p2={r['p2']} の片側に定まらない")
    subj = 1 if r["p1"] == subject else 2
    enemy = 3 - subj
    turns = r["turns"]
    hist = r["strategic_history"]
    if [s["turn"] for s in hist] != list(range(1, len(hist) + 1)):
        fail(f"{path}: strategic_history の turn が 1..N の連番でない")
    if len(hist) != turns:
        fail(f"{path}: strategic_history 件数 {len(hist)} != turns {turns}")
    if [m["turn"] for m in r["metrics"]] != [s["turn"] for s in hist]:
        fail(f"{path}: metrics と strategic_history の turn が一致しない")
    th = {int(k): v for k, v in r["thinking_times"].items()}
    th_p1 = th.get(1, [])
    th_p2 = th.get(2, [])
    if len(th_p1) != turns or len(th_p2) not in (turns, turns - 1):
        fail(f"{path}: thinking_times 件数が不整合 p1={len(th_p1)} p2={len(th_p2)} turns={turns}")
    result = r["result"]
    max_turn_end = result.endswith("_MaxTurns")
    # 終局ラウンドでP2が行動していなければ、そのスナップは手番途中の終局盤面。
    mid_terminal = len(th_p2) == turns - 1
    # 手番途中の決着は、P1の行動中に勝敗が付いた場合（反撃で自軍が全滅した場合を含め、
    # 勝者はP1とは限らない）。MaxTurns終了では起こり得ない。
    if mid_terminal and max_turn_end:
        fail(f"{path}: MaxTurns終了なのにP2手番が欠けている")
    winner = None
    if result.startswith("P1_Win"):
        winner = 1
    elif result.startswith("P2_Win"):
        winner = 2
    elif not result.startswith("Draw"):
        fail(f"{path}: 未知の結果 {result}")
    outcome = "draw" if winner is None else ("win" if winner == subj else "loss")
    # 決着の種類: 上限判定 / 敗者の部隊全滅 / それ以外（首都占領など）。終局盤面で判定する。
    loser = None if winner is None else 3 - winner
    final_loser_units = (
        None if loser is None else side_state(hist[-1], loser)["units"] if hist else None
    )
    if max_turn_end or winner is None:
        end_type = "max_turns" if max_turn_end else "draw"
    elif final_loser_units == 0:
        end_type = "elimination"
    else:
        end_type = "capital_or_other"
    snaps = {}
    hp0_total = extra_total = 0
    for s, m in zip(hist, r["metrics"]):
        t = s["turn"]
        mine = side_state(s, subj)
        theirs = side_state(s, enemy)
        hp0_total += mine["hp0_units"] + theirs["hp0_units"]
        extra_total += mine["extra_cargo_not_listed"] + theirs["extra_cargo_not_listed"]
        # metrics の拠点数と突き合わせ、盤面解釈のずれを検出する。
        if m.get(f"p{subj}_props") != mine["props"] or m.get(f"p{enemy}_props") != theirs["props"]:
            fail(f"{path}: T{t} の拠点数が metrics と一致しない")
        snaps[t] = {
            "my_props": mine["props"], "en_props": theirs["props"],
            "my_units": mine["units"], "en_units": theirs["units"],
            "my_cargo": mine["cargo"], "en_cargo": theirs["cargo"],
            "my_funds": m.get(f"p{subj}_funds"), "en_funds": m.get(f"p{enemy}_funds"),
            # 終局ラウンドが手番途中の盤面か（T==turns かつ P2未行動）
            "mid_terminal": bool(mid_terminal and t == turns),
        }
    my_ms = th.get(subj, [])
    en_ms = th.get(enemy, [])
    return {
        "label": label,
        "map": r["map"],
        "side": "先手" if subj == 1 else "後手",
        "seed": r["seed"],
        "repeat": r.get("repeat", meta.get("repeat", 0)),
        "result": result,
        "outcome": outcome,
        "end_type": end_type,
        "decisive": 0 if max_turn_end or winner is None else 1,
        "max_turn_end": 1 if max_turn_end else 0,
        "turns": turns,
        "my_think_mean_ms": sum(my_ms) / len(my_ms) if my_ms else None,
        "my_think_max_ms": max(my_ms) if my_ms else None,
        "en_think_mean_ms": sum(en_ms) / len(en_ms) if en_ms else None,
        "en_think_max_ms": max(en_ms) if en_ms else None,
        "snaps": snaps,
        "hp0_units": hp0_total,
        "extra_cargo_not_listed": extra_total,
        "_path": str(path),
    }


def collect(label: str, root: Path, variant: str | None = None) -> list[dict]:
    """結果ディレクトリ配下の全局を読む。同一(map,先後,seed,repeat)の重複は停止。

    variant 指定時は games/<variant>/ 配下だけを読む（同一sweepの複数変種から1つを選ぶ）。
    """
    games_dir = root / "games" / variant if variant else root / "games"
    if not games_dir.is_dir():
        fail(f"{games_dir} が無い")
    files = sorted(games_dir.rglob("seed*.json"))
    if not files:
        fail(f"{games_dir} に対局JSONが無い")
    rows = [load_game(f, label) for f in files]
    seen = {}
    for g in rows:
        key = (g["map"], g["side"], g["seed"], g["repeat"])
        if key in seen:
            fail(f"{label}: 重複 {key}: {seen[key]} と {g['_path']}")
        seen[key] = g["_path"]
    return rows


def aggregate_cell(games: list[dict]) -> dict:
    """(入力×マップ×先後)の1セルの集計。"""
    cell: dict = {"games": len(games)}
    outcomes = [g["outcome"] for g in games]
    cell["win"] = outcomes.count("win")
    cell["loss"] = outcomes.count("loss")
    cell["draw"] = outcomes.count("draw")
    cell["win_rate"] = mean_pstd([1.0 if o == "win" else 0.0 for o in outcomes])
    # 決着種別ごとの局数（通常勝利のうち全滅か首都占領か、上限判定かを区別する）。
    cell["end_types"] = {
        f"{g['outcome']}:{g['end_type']}": sum(
            1 for h in games if (h["outcome"], h["end_type"]) == (g["outcome"], g["end_type"])
        )
        for g in games
    }
    cell["decisive_rate"] = mean_pstd([float(g["decisive"]) for g in games])
    cell["turns"] = mean_pstd([float(g["turns"]) for g in games])
    for key in ("my_think_mean_ms", "my_think_max_ms", "en_think_mean_ms", "en_think_max_ms"):
        cell[key] = mean_pstd([g[key] for g in games if g[key] is not None])
    cell["timepoints"] = {}
    for t in TIMEPOINTS:
        present = [g["snaps"][t] for g in games if t in g["snaps"]]
        complete = [s for s in present if not s["mid_terminal"]]
        entry = {
            "n_games": len(games),
            "n_present": len(present),
            "n_mid_terminal": len(present) - len(complete),
            "n_missing_after_end": len(games) - len(present),
        }
        for field in ("my_props", "en_props", "my_units", "en_units", "my_cargo", "en_cargo", "my_funds", "en_funds"):
            entry[field] = mean_pstd([float(s[field]) for s in present])
            entry[field + "_complete_only"] = mean_pstd([float(s[field]) for s in complete])
        cell["timepoints"][str(t)] = entry
    return cell


def fmt(stat: dict, digits: int = 1) -> str:
    if stat["n"] == 0:
        return "欠損"
    return f"{stat['mean']:.{digits}f}±{stat['pstdev']:.{digits}f}"


def write_outputs(out_dir: Path, rows: list[dict], cells: dict, meta: dict) -> None:
    out_dir.mkdir(parents=True, exist_ok=True)
    (out_dir / "aggregate.json").write_text(
        json.dumps({"meta": meta, "cells": cells}, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    with (out_dir / "games.csv").open("w", encoding="utf-8-sig", newline="") as f:
        w = csv.writer(f)
        cols = ["label", "map", "side", "seed", "repeat", "result", "outcome", "end_type", "turns",
                "my_think_mean_ms", "my_think_max_ms", "en_think_mean_ms", "en_think_max_ms"]
        w.writerow(cols)
        for g in rows:
            w.writerow([g[c] for c in cols])
    with (out_dir / "snapshots.csv").open("w", encoding="utf-8-sig", newline="") as f:
        w = csv.writer(f)
        w.writerow(["label", "map", "side", "seed", "repeat", "T", "mid_terminal",
                    "my_props", "en_props", "my_units", "en_units", "my_cargo", "en_cargo",
                    "my_funds", "en_funds"])
        for g in rows:
            for t in TIMEPOINTS:
                s = g["snaps"].get(t)
                if s is None:
                    w.writerow([g["label"], g["map"], g["side"], g["seed"], g["repeat"], t, "欠損"] + [""] * 8)
                else:
                    w.writerow([g["label"], g["map"], g["side"], g["seed"], g["repeat"], t, int(s["mid_terminal"]),
                                s["my_props"], s["en_props"], s["my_units"], s["en_units"],
                                s["my_cargo"], s["en_cargo"], s["my_funds"], s["en_funds"]])
    lines = ["# 比較集計", "", "値は 平均±母標準偏差。自軍=評価対象(subject)。n は時点に盤面がある局数。", ""]
    for key, cell in cells.items():
        label, map_name, side = key.split("|")
        lines += [f"## {label} / {map_name} / {side} (局数 {cell['games']})", ""]
        lines.append(
            f"- 勝/敗/分: {cell['win']}/{cell['loss']}/{cell['draw']}、勝率 {fmt(cell['win_rate'], 3)}、"
            f"決着(最大ターン未満)率 {fmt(cell['decisive_rate'], 3)}、終局ターン {fmt(cell['turns'])}、"
            f"決着種別 {cell['end_types']}"
        )
        lines.append(
            f"- 思考時間ms(局平均): 自軍 {fmt(cell['my_think_mean_ms'])} / 敵 {fmt(cell['en_think_mean_ms'])}、"
            f"(局最大): 自軍 {fmt(cell['my_think_max_ms'])} / 敵 {fmt(cell['en_think_max_ms'])}"
        )
        lines += ["", "| T | n存在/全 | うち終局途中 | 欠損(終局後) | 自拠点 | 敵拠点 | 自個体 | 敵個体 | 自積載 | 敵積載 |",
                  "|---|---|---|---|---|---|---|---|---|---|"]
        for t in TIMEPOINTS:
            e = cell["timepoints"][str(t)]
            lines.append(
                f"| {t} | {e['n_present']}/{e['n_games']} | {e['n_mid_terminal']} | {e['n_missing_after_end']} | "
                f"{fmt(e['my_props'])} | {fmt(e['en_props'])} | {fmt(e['my_units'])} | {fmt(e['en_units'])} | "
                f"{fmt(e['my_cargo'])} | {fmt(e['en_cargo'])} |"
            )
        lines.append("")
    (out_dir / "aggregate.md").write_text("\n".join(lines), encoding="utf-8")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--input", action="append", required=True, metavar="NAME=DIR", help="比較ラベル=結果ディレクトリ（複数指定可）")
    parser.add_argument("--out-dir", required=True)
    parser.add_argument("--expected-games", type=int, default=None, help="各入力の期待局数（不一致なら停止）")
    parser.add_argument("--expected-maps", default=None, help="カンマ区切りの期待マップ")
    parser.add_argument("--expected-seeds", default=None, help="期待seed（例 101-112）。先後とも全seedが必要")
    parser.add_argument("--max-turns", type=int, default=None, help="最大ターン。指定時、MaxTurns終了局の turns が一致することを検証")
    args = parser.parse_args()

    inputs: dict[str, Path] = {}
    variants: dict[str, str | None] = {}
    for raw in args.input:
        if "=" not in raw:
            fail(f"--input は NAME=DIR 形式: {raw}")
        name, _, d = raw.partition("=")
        if name in inputs:
            fail(f"ラベル重複: {name}")
        # `DIR@VARIANT` で同一sweep内の変種を選ぶ（Windowsのドライブ`:`と衝突しない区切り）。
        variant = None
        if "@" in d:
            d, _, variant = d.rpartition("@")
            if not variant or "/" in variant or "\\" in variant:
                fail(f"--input の変種指定が不正: {raw}")
        inputs[name] = Path(d)
        variants[name] = variant

    all_rows: list[dict] = []
    keysets: dict[str, set] = {}
    for label, root in inputs.items():
        rows = collect(label, root, variants[label])
        all_rows += rows
        keysets[label] = {(g["map"], g["side"], g["seed"], g["repeat"]) for g in rows}
        if args.expected_games is not None and len(rows) != args.expected_games:
            fail(f"{label}: 局数 {len(rows)} != 期待 {args.expected_games}")
        if args.expected_maps:
            maps = {m.strip() for m in args.expected_maps.split(",")}
            if {g["map"] for g in rows} != maps:
                fail(f"{label}: マップ集合 {sorted({g['map'] for g in rows})} != {sorted(maps)}")
        if args.expected_seeds:
            seeds = parse_seeds(args.expected_seeds)
            for m in {g["map"] for g in rows}:
                for side in ("先手", "後手"):
                    got = {g["seed"] for g in rows if g["map"] == m and g["side"] == side}
                    if got != seeds:
                        fail(f"{label}/{m}/{side}: seed 欠落={sorted(seeds - got)} 余剰={sorted(got - seeds)}")
        if args.max_turns is not None:
            for g in rows:
                if g["max_turn_end"] and g["turns"] != args.max_turns:
                    fail(f"{g['_path']}: MaxTurns終了だが turns={g['turns']} != {args.max_turns}")
                if g["turns"] > args.max_turns:
                    fail(f"{g['_path']}: turns={g['turns']} が最大ターン超過")
    # 入力間で同じ(map,先後,seed,repeat)が揃っていること（対応のある比較にするため）
    first = next(iter(keysets.values()))
    for label, ks in keysets.items():
        if ks != first:
            fail(f"{label}: 他入力と局の集合が違う 欠落={sorted(first - ks)[:5]} 余剰={sorted(ks - first)[:5]}")

    grouped: dict[str, list[dict]] = defaultdict(list)
    for g in all_rows:
        grouped[f"{g['label']}|{g['map']}|{g['side']}"].append(g)
    cells = {k: aggregate_cell(v) for k, v in sorted(grouped.items())}
    meta = {
        "inputs": {k: str(v) + (f"@{variants[k]}" if variants[k] else "") for k, v in inputs.items()},
        "games_per_input": {k: len(v) for k, v in keysets.items()},
        "timepoints": list(TIMEPOINTS),
        "hp0_units_total": sum(g["hp0_units"] for g in all_rows),
        "extra_cargo_not_listed_total": sum(g["extra_cargo_not_listed"] for g in all_rows),
    }
    out = Path(args.out_dir)
    # 既存の出力を上書きしない。
    for name in ("aggregate.json", "aggregate.md", "games.csv", "snapshots.csv"):
        if (out / name).exists():
            fail(f"{out / name} が既にある（上書きしない）。別の --out-dir を指定する")
    write_outputs(out, all_rows, cells, meta)
    print(f"OK: {len(all_rows)} 局, {len(cells)} セル -> {args.out_dir}")
    print(f"  hp<=0 個体(除外)={meta['hp0_units_total']}, units未掲載の積載個体(追加計上)={meta['extra_cargo_not_listed_total']}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
