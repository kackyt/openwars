"""Issue #132: V4 生産判断の所要時間ベンチマークと生産結果一致検証スクリプト。

- `scripts/matchup_runner.py` を使い、並列ワーカーで V4 vs V4 を実行する。
- 各手番の `production_plan.decision_elapsed_us` をマップ別に集計し、
  平均・p95・最大・600ms超過手番数を JSON と Markdown 表で出力する。
- `--dump-decisions` / `--compare-decisions` で、毎ターンの実際の生産コマンド
  (unit_type, target_x, target_y) の完全一致を機械検証する。
"""

from __future__ import annotations

import argparse
import json
import math
import re
import sys
from collections import defaultdict
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from scripts import matchup_runner

SMALL_MAP_NAMES = (
    "map_1",
    "map_2",
    "map_5",
    "map_12",
    "map_13",
    "map_15",
    "map_29",
    "map_32",
    "map_42",
)
STANDARD_MAP_NAMES = tuple(
    f"map_{i}" for i in range(1, 57) if f"map_{i}" not in SMALL_MAP_NAMES
)
ISLAND_MAP_NAMES = ("map_3", "map_19", "map_33", "map_37", "map_41")

PRODUCE_RE = re.compile(
    r"ProduceUnitCommand\s*\{[^}]*target_x:\s*(\d+),\s*target_y:\s*(\d+),\s*unit_type:\s*([A-Za-z0-9_]+)"
)


def parse_seeds(spec: str) -> list[int]:
    seeds: list[int] = []
    for part in spec.split(","):
        part = part.strip()
        if not part:
            continue
        if "-" in part:
            a, b = part.split("-", 1)
            seeds.extend(range(int(a), int(b) + 1))
        else:
            seeds.append(int(part))
    return seeds


def extract_produces(actions_taken: list[str]) -> list[list]:
    out: list[list] = []
    for act in actions_taken:
        if "ProduceUnitCommand" in act:
            m = PRODUCE_RE.search(act)
            if m:
                out.append([m.group(3), int(m.group(1)), int(m.group(2))])
            else:
                out.append([act])
    return out


def percentile(sorted_vals: list[float], pct: float) -> float:
    if not sorted_vals:
        return 0.0
    idx = min(len(sorted_vals) - 1, math.ceil(len(sorted_vals) * pct) - 1)
    return sorted_vals[max(0, idx)]


def run_one(spec: dict, max_turns: int, grid_type: str, server_bin: str, dump_decisions: bool):
    map_name = spec["map"]
    seed = spec["seed"]
    cmd = [server_bin]
    client = matchup_runner.McpServerClient(cmd)
    turn_times_us: list[dict] = []
    decisions: dict[str, list[list]] = {}
    turns_played = 0
    game_over = None
    try:
        client.call_tool("load_map", {"map_name": map_name, "grid_type": grid_type, "seed": seed})
        client.call_tool("set_player_ai_version", {"player_id": 1, "version": "V4"})
        client.call_tool("set_player_ai_version", {"player_id": 2, "version": "V4"})
        for round_num in range(1, max_turns + 1):
            for _side_idx in (1, 2):
                res = client.call_tool("simulate_ai_turn", {})
                if not isinstance(res, dict) or "error" in res:
                    raise RuntimeError(f"{map_name} seed={seed} R{round_num}: {res}")
                pid = res.get("player_id", _side_idx)
                pp = res.get("production_plan") or {}
                us = int(pp.get("decision_elapsed_us", 0))
                turn_times_us.append({"round": round_num, "player_id": pid, "us": us})
                if dump_decisions:
                    decisions[f"R{round_num}_P{pid}"] = extract_produces(res.get("actions_taken", []))
                turns_played = round_num
                st = client.call_tool("get_board_state", {})
                if isinstance(st, dict) and st.get("game_over"):
                    game_over = st.get("game_over")
                    break
            if game_over:
                break
    finally:
        client.close()
    return {
        "map": map_name,
        "seed": seed,
        "turns_played": turns_played,
        "game_over": game_over,
        "turn_times_us": turn_times_us,
        "decisions": decisions,
    }


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--maps", default="map_3,map_40", help="カンマ区切り、または standard / small / island")
    parser.add_argument("--seeds", default="1-2")
    parser.add_argument("--max-turns", type=int, default=60)
    parser.add_argument("--grid-type", default="hex")
    parser.add_argument("--jobs", type=int, default=8)
    parser.add_argument("--server-bin", default=str(matchup_runner.default_server_path()))
    parser.add_argument("--out-json", default=None)
    parser.add_argument("--dump-decisions", default=None)
    parser.add_argument("--compare-decisions", default=None)
    parser.add_argument("--threshold-ms", type=float, default=600.0)
    args = parser.parse_args()

    if args.maps == "standard":
        maps = list(STANDARD_MAP_NAMES)
    elif args.maps == "small":
        maps = list(SMALL_MAP_NAMES)
    elif args.maps == "island":
        maps = list(ISLAND_MAP_NAMES)
    else:
        maps = [m.strip() for m in args.maps.split(",") if m.strip()]
    seeds = parse_seeds(args.seeds)
    server_bin = str(Path(args.server_bin).resolve())
    dump_needed = bool(args.dump_decisions or args.compare_decisions)

    specs = [{"map": m, "seed": s} for m in maps for s in seeds]
    print(f"Running {len(specs)} games ({len(maps)} maps x {len(seeds)} seeds, max_turns={args.max_turns}, jobs={args.jobs}) with {server_bin}", flush=True)

    from concurrent.futures import ThreadPoolExecutor, as_completed

    results = []
    done = 0
    with ThreadPoolExecutor(max_workers=max(1, args.jobs)) as ex:
        futs = [ex.submit(run_one, spec, args.max_turns, args.grid_type, server_bin, dump_needed) for spec in specs]
        for fut in as_completed(futs):
            r = fut.result()
            results.append(r)
            done += 1
            vals = sorted(x["us"] / 1000.0 for x in r["turn_times_us"])
            mx = vals[-1] if vals else 0.0
            print(f"  [{done}/{len(specs)}] {r['map']} s={r['seed']} turns={r['turns_played']} max={mx:.1f}ms", flush=True)

    by_map: dict[str, list[dict]] = defaultdict(list)
    for r in results:
        by_map[r["map"]].append(r)

    summary = {}
    print("\n| Map | Games | Turns | Mean (ms) | P95 (ms) | Max (ms) | Worst (seed,R,P) | >600ms |")
    print("|---|---:|---:|---:|---:|---:|---|---:|")
    over_total = 0
    for m in sorted(by_map.keys(), key=lambda x: int(x.split("_")[1]) if "_" in x else x):
        all_ms = []
        worst = (0.0, 0, 0, 0)
        for r in by_map[m]:
            for item in r["turn_times_us"]:
                ms = item["us"] / 1000.0
                all_ms.append(ms)
                if ms > worst[0]:
                    worst = (ms, r["seed"], item["round"], item["player_id"])
        all_ms.sort()
        mean_ms = sum(all_ms) / len(all_ms) if all_ms else 0.0
        p95_ms = percentile(all_ms, 0.95)
        max_ms = all_ms[-1] if all_ms else 0.0
        over = sum(1 for v in all_ms if v > args.threshold_ms)
        over_total += over
        summary[m] = {
            "games": len(by_map[m]),
            "turns": len(all_ms),
            "mean_ms": round(mean_ms, 3),
            "p95_ms": round(p95_ms, 3),
            "max_ms": round(max_ms, 3),
            "worst": {"ms": round(worst[0], 3), "seed": worst[1], "round": worst[2], "player": worst[3]},
            "over_threshold": over,
        }
        print(f"| {m} | {len(by_map[m])} | {len(all_ms)} | {mean_ms:.2f} | {p95_ms:.2f} | {max_ms:.2f} | s{worst[1]} R{worst[2]} P{worst[3]} | {over} |")

    if args.out_json:
        p = Path(args.out_json)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(json.dumps({"threshold_ms": args.threshold_ms, "summary": summary}, indent=2, ensure_ascii=False), encoding="utf-8")

    current_decisions = {f"{r['map']}_s{r['seed']}": r["decisions"] for r in results}
    if args.dump_decisions:
        p = Path(args.dump_decisions)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(json.dumps(current_decisions, ensure_ascii=False, sort_keys=True), encoding="utf-8")
        print(f"\nDumped decisions to {p}")

    if args.compare_decisions:
        base = json.loads(Path(args.compare_decisions).read_text(encoding="utf-8"))
        missing = sorted(set(current_decisions) - set(base))
        for key in missing:
            print(f"MISSING {key}: baseline does not contain this game")
        mismatches = 0
        checked = 0
        for key in sorted(set(current_decisions) & set(base)):
            checked += 1
            cur_g = current_decisions[key]
            base_g = base[key]
            if cur_g != base_g:
                mismatches += 1
                for tk in sorted(set(cur_g) | set(base_g), key=lambda k: (int(k.split("_")[0][1:]), int(k.split("_")[1][1:]))):
                    if cur_g.get(tk) != base_g.get(tk):
                        print(f"MISMATCH {key} {tk}: base={base_g.get(tk)} cur={cur_g.get(tk)}")
                        break
        print(f"\nDecision comparison: checked={checked} games, missing={len(missing)}, mismatches={mismatches}")
        if missing or checked == 0 or mismatches > 0:
            return 2

    print(f"\nTotal turns over {args.threshold_ms:.0f}ms: {over_total}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
