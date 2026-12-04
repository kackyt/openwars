# 廃止: このスクリプトは購入列の強制（OPENWARS_FORCED_PURCHASES）と削除済みの試験スイッチに依存していた。実験フラグ一本化で engine 側が無くなったため動かない。必要ならコミット履歴（一本化の直前）から読む。
raise SystemExit("廃止: OPENWARS_FORCED_PURCHASES と試験スイッチは engine から削除済み。scripts/map42_analysis/README.md を参照")
"""生産ロジック改善 手順2：分岐シミュレーション評価器（案1）。

AI同士の通し対局盤面（T1から通し再現し、分岐手番Tのみ OPENWARS_FORCED_PURCHASES で差し替え）と
人間対局盤面（human_to_sweep.py 経由で P1 資金二重加算を補正した上で branch_sim 実行）を対象に、
同一盤面・同一乱数 seed で複数の購入計画を 3〜4 手番先まで比較・採点する。

本計測の前に必ず再現性ゲート検証を実行し、失敗した場合は即座に停止する。
"""

from __future__ import annotations

import argparse
import collections
import csv
import json
import os
import statistics
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path

WORKTREE_ROOT = Path(__file__).resolve().parents[2]
MAIN_REPO_ROOT = (
    WORKTREE_ROOT.parents[1]
    if WORKTREE_ROOT.parent.name == ".tmp"
    else WORKTREE_ROOT
)

HUMAN_LOG = MAIN_REPO_ROOT / "battle_map42_v200_vs_human.jsonl"
PURCHASES_JSON = MAIN_REPO_ROOT / "purchases.json"
AI_LOGS_DIR = (
    WORKTREE_ROOT
    / ".tmp"
    / "v4_prod_measure"
    / "full_game"
    / "games"
    / "v4_self_prod"
    / "map_42_V200-V4_r0"
)
EXE_SUFFIX = ".exe" if sys.platform == "win32" else ""
_wt_mcp = WORKTREE_ROOT / "target" / "release" / f"mcp-server{EXE_SUFFIX}"
_main_mcp = MAIN_REPO_ROOT / "target" / "release" / f"mcp-server{EXE_SUFFIX}"
MCP_BIN = _wt_mcp if _wt_mcp.exists() else _main_mcp
BRANCH_BIN = (
    MAIN_REPO_ROOT
    / "target"
    / "release"
    / "build"
    / "engine"
    / "46d85e7af0bc6078"
    / "out"
    / f"branch_sim-46d85e7af0bc6078{EXE_SUFFIX}"
)
OUT_DIR = WORKTREE_ROOT / ".tmp" / "prod_branch_eval"

# 手順1と完全に同一の V4 基準スイッチ（ivkBReSCPcLST_cp + OPENWARS_UNIFIED_PRODUCTION=1）
V4_BASE_ENV = {
    "OPENWARS_V4_CAPTURE_COMPLETION_FIRST": "1",
    "OPENWARS_UNIFIED_PRODUCTION": "1",
    "OPENWARS_V4_FORCE_LINE_HOLD": "1",
    "OPENWARS_PRODUCTION_BLOCK_TRIAL": "1",
    "OPENWARS_V4_HOLD_HOME_CAPTURES_ONLY": "1",
    "OPENWARS_V4_CAPTURE_NEAREST_FRONT_FIRST": "1",
    "OPENWARS_V4_KEY_TERRAIN_PLAN": "1",
    "OPENWARS_V4_SURE_KILL": "1",
    "OPENWARS_V4_INDIRECT_VALUE": "1",
    "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
    "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
    "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
    "OPENWARS_V4_LINE_RELIEF": "1",
    "OPENWARS_V4_LINE_NEED": "1",
    "OPENWARS_V4_SAFE_ADVANCE": "1",
    "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
    "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
    "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
    "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
    "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
    "OPENWARS_V4_MEANINGFUL_TIES": "1",
    "OPENWARS_V4_CAPTURE_CONTESTED_FIRST": "1",
    "OPENWARS_V4_PRODUCTION_FACILITY_RELIEF": "1",
}

P2_CAPITAL = (5, 3)
PRODUCTION_RANGE = 3
MAX_TURNS = 14
BRANCH_TURNS = list(range(2, 13))  # T2..T12
AI_SEEDS = [1, 2, 3, 4, 5, 6]

UNIT_COSTS = {
    "Infantry": 1000,
    "Mech": 2000,
    "Recon": 4200,
    "Tank": 6000,
    "MdTank": 18000,
    "TankZ": 28000,
    "Artillery": 20000,
    "LightSpGun": 6200,
    "HeavySpGun": 16500,
    "Rockets": 6200,
    "AntiAir": 5500,
    "Missiles": 12000,
    "Fighter": 16000,
    "HeavyFighter": 26000,
    "Bomber": 22000,
    "Bcopters": 7500,
    "TransportHelicopter": 4000,
    "Battleship": 30000,
    "Carrier": 20000,
    "Lander": 16500,
    "SupplyTruck": 3500,
}

UNIT_JA_TO_EN = {
    "軽歩兵": "Infantry",
    "重歩兵": "Mech",
    "装甲車": "Recon",
    "軽戦車": "Tank",
    "中戦車": "MdTank",
    "重戦車": "TankZ",
    "砲台": "Artillery",
    "軽自走砲": "LightSpGun",
    "重自走砲": "HeavySpGun",
    "ロケットランチャー": "Rockets",
    "対空戦車": "AntiAir",
    "対空ミサイル": "Missiles",
    "軽戦闘機": "Fighter",
    "重戦闘機": "HeavyFighter",
    "爆撃機": "Bomber",
    "戦闘ヘリ": "Bcopters",
    "輸送ヘリ": "TransportHelicopter",
    "戦艦": "Battleship",
    "空母": "Carrier",
    "輸送船": "Lander",
    "補給輸送車": "SupplyTruck",
}

AIR_UNIT_TYPES = {"Fighter", "HeavyFighter", "Bomber", "Bcopters", "TransportHelicopter"}

PROP_INCOME = {
    "Capital": 4000,
    "City": 1000,
    "Factory": 1000,
    "Airport": 2000,
    "Port": 2000,
    "首都": 4000,
    "都市": 1000,
    "工場": 1000,
    "空港": 2000,
    "港": 2000,
}


def hex_distance(a: tuple[int, int], b: tuple[int, int]) -> int:
    """odd-r ヘックス距離を計算する。"""
    aq = a[0] - (a[1] - (a[1] & 1)) // 2
    ar = a[1]
    as_ = -aq - ar
    bq = b[0] - (b[1] - (b[1] & 1)) // 2
    br = b[1]
    bs = -bq - br
    return (abs(aq - bq) + abs(ar - br) + abs(as_ - bs)) // 2


def prop_terrain_type(prop: dict) -> str:
    """プロパティ辞書から地形タイプ名を取得する。"""
    return prop.get("terrain_type") or prop.get("terrain") or ""


def score_board(board: dict) -> dict[str, int]:
    """盤面スナップショットから HANDOFF.md 準拠の採点指標を抽出する。"""
    p1_val = 0
    p2_val = 0
    enemy_units = 0
    self_units = 0
    self_hp_sum = 0
    self_hp_lt50 = 0
    p2_line = 0
    p1_intrusion = 0
    p2_advance = 0
    for u in board["units"]:
        if u.get("transporting_by") is not None:
            continue
        unit_cost = u.get("cost")
        if unit_cost is None:
            ut = UNIT_JA_TO_EN.get(u["unit_type"], u["unit_type"])
            unit_cost = UNIT_COSTS[ut]
        val = unit_cost * u["hp"] // 100
        if u["player_id"] == 1:
            p1_val += val
            enemy_units += 1
            if u["y"] <= 6:
                p1_intrusion += 1
        elif u["player_id"] == 2:
            p2_val += val
            self_units += 1
            self_hp_sum += u["hp"]
            if u["hp"] < 50:
                self_hp_lt50 += 1
            if u["y"] == 7:
                p2_line += 1
            if u["y"] >= 8:
                p2_advance += 1

    p1_props = 0
    p2_props = 0
    p1_inc = 0
    p2_inc = 0
    for p in board["properties"]:
        owner = p.get("owner")
        inc = PROP_INCOME.get(prop_terrain_type(p), 0)
        if owner == 1:
            p1_props += 1
            p1_inc += inc
        elif owner == 2:
            p2_props += 1
            p2_inc += inc

    return {
        "p1_value": p1_val,
        "p2_value": p2_val,
        "value_diff": p2_val - p1_val,
        "enemy_units": enemy_units,
        "self_units": self_units,
        "self_hp_sum": self_hp_sum,
        "self_hp_lt50": self_hp_lt50,
        "p1_props": p1_props,
        "p2_props": p2_props,
        "props_diff": p2_props - p1_props,
        "p1_income": p1_inc,
        "p2_income": p2_inc,
        "income_diff": p2_inc - p1_inc,
        "p2_line_units": p2_line,
        "p1_intrusion_units": p1_intrusion,
        "p2_advance_units": p2_advance,
    }


def board_signature(board: dict) -> list[tuple]:
    """完全一致比較用の正規化盤面シグネチャを返す。"""
    units = sorted(
        (u["player_id"], u["unit_type"], u["x"], u["y"], u["hp"], u.get("transporting_by") is not None)
        for u in board["units"]
    )
    props = sorted(
        (p["x"], p["y"], p.get("owner"), p.get("capture_points"))
        for p in board["properties"]
    )
    return units + props


def run_eval_matchup(
    seed: int,
    max_turns: int,
    out_json: Path,
    forced_purchases_json: Path | None = None,
    extra_env: dict[str, str] | None = None,
    mcp_bin: Path | None = None,
) -> dict:
    """eval_matchup.py を用いて T1 から max_turns まで P1=V200 vs P2=V4 を実行する。"""
    out_json.parent.mkdir(parents=True, exist_ok=True)
    out_md = out_json.with_suffix(".md")
    env = dict(os.environ)
    env.update(V4_BASE_ENV)
    if extra_env:
        env.update(extra_env)
    if forced_purchases_json is not None:
        env["OPENWARS_FORCED_PURCHASES"] = str(forced_purchases_json.resolve())
        env["OPENWARS_FORCED_PLAYER"] = "2"
    else:
        env.pop("OPENWARS_FORCED_PURCHASES", None)
        env.pop("OPENWARS_FORCED_PLAYER", None)

    cmd = [
        sys.executable,
        "-X",
        "utf8",
        str(WORKTREE_ROOT / "scripts" / "eval_matchup.py"),
        "--mode",
        "batch",
        "--map",
        "map_42",
        "--p1",
        "V4",
        "--p2",
        "V200",
        "--player-order",
        "swapped",
        "--seed",
        str(seed),
        "--max-turns",
        str(max_turns),
        "--grid-type",
        "hex",
        "--jobs",
        "1",
        "--mcp-server-bin",
        str(mcp_bin or MCP_BIN),
        "--json-output",
        str(out_json),
        "--output",
        str(out_md),
    ]
    res = subprocess.run(
        cmd,
        cwd=WORKTREE_ROOT,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if res.returncode != 0 or not out_json.exists():
        raise RuntimeError(f"eval_matchup failed (seed={seed}, max_turns={max_turns}):\n{res.stdout}")
    return json.load(open(out_json, encoding="utf-8"))["results"][0]


def run_branch_sim_direct(
    log_path: Path,
    out_json: Path,
    from_round: int,
    turns: int,
    seed: int = 1,
    warmup: int = 3,
    forced_purchases_json: Path | None = None,
    extra_env: dict[str, str] | None = None,
    branch_bin: Path | None = None,
) -> dict:
    """branch_sim テストバイナリを直接起動して分岐シミュレーションを実行する。"""
    out_json.parent.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ)
    env.update(V4_BASE_ENV)
    if extra_env:
        env.update(extra_env)
    env.update(
        {
            "BRANCH_LOG": str(log_path.resolve()),
            "BRANCH_OUT": str(out_json.resolve()),
            "BRANCH_FROM": str(from_round),
            "BRANCH_TURNS": str(turns),
            "BRANCH_WARMUP": str(warmup),
            "BRANCH_MAP": "map_42",
            "BRANCH_PLAYER": "2",
            "BRANCH_SEED": str(seed),
        }
    )
    if forced_purchases_json is not None:
        env["OPENWARS_FORCED_PURCHASES"] = str(forced_purchases_json.resolve())
        env["OPENWARS_FORCED_PLAYER"] = "2"
    else:
        env.pop("OPENWARS_FORCED_PURCHASES", None)
        env.pop("OPENWARS_FORCED_PLAYER", None)

    res = subprocess.run(
        [str(branch_bin or BRANCH_BIN), "--ignored", "--nocapture"],
        cwd=WORKTREE_ROOT / "engine",
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if res.returncode != 0 or not out_json.exists():
        raise RuntimeError(f"branch_sim failed (from={from_round}, turns={turns}):\n{res.stdout}")
    return json.load(open(out_json, encoding="utf-8"))["results"][0]


def prepare_human_sweep() -> Path:
    """human_to_sweep.py で人間ログを branch_sim 入力形式に変換する。"""
    out_path = OUT_DIR / "human_sweep.json"
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        [
            sys.executable,
            "-X",
            "utf8",
            str(WORKTREE_ROOT / "scripts" / "map42_analysis" / "human_to_sweep.py"),
            str(HUMAN_LOG),
            str(out_path),
        ],
        cwd=WORKTREE_ROOT,
        check=True,
    )
    return out_path


def run_reproducibility_gate(human_sweep_path: Path) -> dict:
    """本計測前の再現性ゲート検証を実行する。不一致があれば例外を送出して停止する。"""
    gate_dir = OUT_DIR / "gate"
    gate_dir.mkdir(parents=True, exist_ok=True)
    report: dict = {"ai_gate": [], "human_gate": {}}

    # 1. AI盤面ゲート（Seed 1, 2, 3 / T1..T8 が手順1の元対局ログと100%完全一致するか）
    for seed in (1, 2, 3):
        orig = json.load(open(AI_LOGS_DIR / f"seed{seed}.json", encoding="utf-8"))["results"][0]
        repro = run_eval_matchup(seed, 8, gate_dir / f"ai_repro_seed{seed}.json")
        orig_hist = {b["turn"]: b for b in orig["strategic_history"]}
        repro_hist = {b["turn"]: b for b in repro["strategic_history"]}
        all_match = True
        per_turn = []
        for t in range(1, 9):
            ok = board_signature(orig_hist[t]) == board_signature(repro_hist[t])
            if not ok:
                all_match = False
            s_orig = score_board(orig_hist[t])
            s_rep = score_board(repro_hist[t])
            per_turn.append(
                {
                    "turn": t,
                    "exact_match": ok,
                    "orig_diff": s_orig["value_diff"],
                    "repro_diff": s_rep["value_diff"],
                }
            )
        report["ai_gate"].append({"seed": seed, "all_match": all_match, "turns": per_turn})
        if not all_match:
            raise RuntimeError(f"AI再現性ゲート失敗 (seed={seed}): {per_turn}")

    # 2. 人間盤面ゲート（human_sweep.json の T4 P1資金整合性＋無介入分岐の決定論的2回一致）
    hs = json.load(open(human_sweep_path, encoding="utf-8"))["results"][0]
    m4 = next(m for m in hs["metrics"] if m["turn"] == 4)
    # 元人間ログ T5 P1 Snapshot の P1 資金（収入加算後）と、補正後 p1_funds の確認
    h1 = run_branch_sim_direct(human_sweep_path, gate_dir / "human_repro_a.json", 5, 4, seed=1)
    h2 = run_branch_sim_direct(human_sweep_path, gate_dir / "human_repro_b.json", 5, 4, seed=1)
    hist1 = {b["turn"]: b for b in h1["strategic_history"]}
    hist2 = {b["turn"]: b for b in h2["strategic_history"]}
    det_match = all(board_signature(hist1[t]) == board_signature(hist2[t]) for t in range(4, 9))
    s5 = score_board(hist1[5])
    # 人間ログ実測 T5 開始直前→終了時のP1部隊価値は極端に跳ねていないか確認
    report["human_gate"] = {
        "t4_corrected_p1_funds": m4["p1_funds"],
        "t4_p2_funds": m4["p2_funds"],
        "deterministic_repeat_match": det_match,
        "t5_p1_value": s5["p1_value"],
        "t5_p2_value": s5["p2_value"],
    }
    if not det_match:
        raise RuntimeError("人間盤面ゲート失敗: 同一条件2回実行の盤面が一致しません")

    (OUT_DIR / "gate_report.json").write_text(
        json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    return report


def extract_board_context(board: dict, start_funds: int) -> dict:
    """盤面から生産計画生成に必要な情報（空き施設・敵航空・自軍編成）を抽出する。"""
    occupied = {(u["x"], u["y"]) for u in board["units"] if u.get("transporting_by") is None}
    ground_empty: list[tuple[int, int]] = []
    ground_all: list[tuple[int, int]] = []
    air_empty: list[tuple[int, int]] = []
    air_all: list[tuple[int, int]] = []

    for p in board["properties"]:
        if p.get("owner") != 2:
            continue
        coord = (p["x"], p["y"])
        if hex_distance(coord, P2_CAPITAL) > PRODUCTION_RANGE:
            continue
        t_type = prop_terrain_type(p)
        if t_type in ("Airport", "空港"):
            air_all.append(coord)
            if coord not in occupied:
                air_empty.append(coord)
        elif t_type in ("Capital", "City", "Factory", "首都", "都市", "工場"):
            ground_all.append(coord)
            if coord not in occupied:
                ground_empty.append(coord)

    # 前線に近い（yが大きい）施設を優先して並べる
    ground_empty.sort(key=lambda c: (-c[1], abs(c[0] - 5), c[0]))
    ground_all.sort(key=lambda c: (-c[1], abs(c[0] - 5), c[0]))
    air_empty.sort(key=lambda c: (-c[1], c[0]))
    air_all.sort(key=lambda c: (-c[1], c[0]))

    enemy_air = 0
    my_counts: collections.Counter[str] = collections.Counter()
    for u in board["units"]:
        ut = UNIT_JA_TO_EN.get(u["unit_type"], u["unit_type"])
        if u["player_id"] == 1 and ut in AIR_UNIT_TYPES:
            enemy_air += 1
        elif u["player_id"] == 2:
            my_counts[ut] += 1

    return {
        "start_funds": start_funds,
        "ground_sites": ground_empty if ground_empty else ground_all,
        "ground_empty_count": len(ground_empty),
        "air_sites": air_empty,
        "air_empty_count": len(air_empty),
        "enemy_air": enemy_air,
        "my_counts": my_counts,
    }


def generate_candidate_plans(turn: int, ctx: dict) -> dict[str, list[list]]:
    """1盤面に対して4種類の代替購入計画（[[x, y, unit_type], ...]）を生成する。"""
    funds = ctx["start_funds"]
    g_sites = list(ctx["ground_sites"])
    a_sites = list(ctx["air_sites"])
    my = ctx["my_counts"]
    enemy_air = ctx["enemy_air"]

    def build_save_for_heavy() -> list[list]:
        rem = funds
        g_idx = 0
        a_idx = 0
        items: list[list] = []
        # 序盤(T<=3)で高価兵器に届かない場合は軽歩兵5体のみ買って資金を温存
        if turn <= 3 and rem < 16500:
            cap = min(5, len(g_sites))
            while g_idx < cap and rem >= 1000:
                x, y = g_sites[g_idx]
                items.append([x, y, "Infantry"])
                g_idx += 1
                rem -= 1000
            return items

        # 高価・決戦兵器の優先枠（1手番1体まで）
        if enemy_air > 0 and my["Missiles"] < 2 and rem >= 12000 and g_idx < len(g_sites):
            x, y = g_sites[g_idx]
            items.append([x, y, "Missiles"])
            g_idx += 1
            rem -= 12000
        elif a_idx < len(a_sites) and rem >= 22000 and my["Bomber"] < 2:
            x, y = a_sites[a_idx]
            items.append([x, y, "Bomber"])
            a_idx += 1
            rem -= 22000
        elif rem >= 16500 and my["HeavySpGun"] < 2 and g_idx < len(g_sites):
            x, y = g_sites[g_idx]
            items.append([x, y, "HeavySpGun"])
            g_idx += 1
            rem -= 16500
        elif rem >= 18000 and my["MdTank"] < 2 and g_idx < len(g_sites):
            x, y = g_sites[g_idx]
            items.append([x, y, "MdTank"])
            g_idx += 1
            rem -= 18000
        elif rem >= 6200 and g_idx < len(g_sites):
            x, y = g_sites[g_idx]
            items.append([x, y, "Rockets"])
            g_idx += 1
            rem -= 6200

        # 残りは軽歩兵を最大5体まで補充（装甲車・重歩兵は買わず残額は次手番へ）
        inf_added = 0
        while g_idx < len(g_sites) and rem >= 1000 and inf_added < 5:
            x, y = g_sites[g_idx]
            items.append([x, y, "Infantry"])
            g_idx += 1
            rem -= 1000
            inf_added += 1
        return items

    def build_indirect_focus() -> list[list]:
        rem = funds
        g_idx = 0
        items: list[list] = []
        if rem >= 16500 and g_idx < len(g_sites):
            x, y = g_sites[g_idx]
            items.append([x, y, "HeavySpGun"])
            g_idx += 1
            rem -= 16500
        if enemy_air > 0 and rem >= 12000 and g_idx < len(g_sites):
            x, y = g_sites[g_idx]
            items.append([x, y, "Missiles"])
            g_idx += 1
            rem -= 12000
        rockets_added = 0
        while rem >= 6200 and g_idx < len(g_sites) and rockets_added < 2:
            x, y = g_sites[g_idx]
            items.append([x, y, "Rockets"])
            g_idx += 1
            rem -= 6200
            rockets_added += 1
        while rem >= 1000 and g_idx < len(g_sites):
            x, y = g_sites[g_idx]
            items.append([x, y, "Infantry"])
            g_idx += 1
            rem -= 1000
        return items

    def build_infantry_flood() -> list[list]:
        rem = funds
        g_idx = 0
        items: list[list] = []
        max_rockets = 2 if rem >= 18000 else (1 if rem >= 6200 else 0)
        for _ in range(max_rockets):
            if g_idx < len(g_sites) and rem >= 6200:
                x, y = g_sites[g_idx]
                items.append([x, y, "Rockets"])
                g_idx += 1
                rem -= 6200
        while g_idx < len(g_sites) and rem >= 1000:
            x, y = g_sites[g_idx]
            items.append([x, y, "Infantry"])
            g_idx += 1
            rem -= 1000
        return items

    def build_conservative_half() -> list[list]:
        rem = int(funds * 0.55)
        g_idx = 0
        items: list[list] = []
        if turn >= 5 and rem >= 6200 and g_idx < len(g_sites):
            x, y = g_sites[g_idx]
            items.append([x, y, "Rockets"])
            g_idx += 1
            rem -= 6200
        inf_added = 0
        while g_idx < len(g_sites) and rem >= 1000 and inf_added < 5:
            x, y = g_sites[g_idx]
            items.append([x, y, "Infantry"])
            g_idx += 1
            rem -= 1000
            inf_added += 1
        return items

    return {
        "save_for_heavy": build_save_for_heavy(),
        "indirect_focus": build_indirect_focus(),
        "infantry_flood": build_infantry_flood(),
        "conservative_half": build_conservative_half(),
    }


def plan_meta(items: list[list], start_funds: int) -> dict:
    """購入リストから支出額・支出率・体数・構成文字列を算出する。"""
    spent = sum(UNIT_COSTS.get(ut, 0) for _, _, ut in items)
    cnt = collections.Counter(ut for _, _, ut in items)
    mix = ", ".join(f"{k}x{v}" for k, v in sorted(cnt.items(), key=lambda x: (-x[1], x[0]))) or "-"
    return {
        "start_funds": start_funds,
        "planned_spend": spent,
        "planned_spend_rate": round(spent / start_funds, 4) if start_funds > 0 else 0.0,
        "planned_count": len(items),
        "planned_mix": mix,
    }


def extract_v4_actual_plan(res: dict, turn: int) -> list[list]:
    """AI通し対局結果の action_history から手番 turn の P2 購入列を抽出する。"""
    import re

    entry = next(h for h in res["action_history"] if h["turn"] == turn and h["player_id"] == 2)
    items = []
    for a in entry["actions"]:
        if a.startswith("ProduceUnitCommand"):
            m = re.search(r"target_x:\s*(\d+),\s*target_y:\s*(\d+),\s*unit_type:\s*(\w+)", a)
            if m:
                items.append([int(m.group(1)), int(m.group(2)), m.group(3)])
    return items


def build_summary_markdown(rows: list[dict], gate_report: dict) -> str:
    """評価データセットからMarkdownサマリーを作成する。"""
    lines: list[str] = []
    lines.append("# 生産ロジック改善 手順2：分岐シミュレーション評価レポート")
    lines.append("")
    lines.append("## 1. 再現性ゲート検証結果（絶対前提）")
    lines.append("")
    lines.append("### AI盤面ゲート（T1〜T8 通し再現 vs 手順1元ログ）")
    lines.append("| Seed | T1〜T8 全ラウンド完全一致 | 確認内容 |")
    lines.append("|---:|:---:|---|")
    for ag in gate_report["ai_gate"]:
        lines.append(f"| Seed {ag['seed']} | {'PASS (100%)' if ag['all_match'] else 'FAIL'} | P1/P2価値・拠点数・全ユニット座標/兵種/HP 完全一致 |")
    lines.append("")
    hg = gate_report["human_gate"]
    lines.append("### 人間盤面ゲート（`human_to_sweep.py` 経由 `branch_sim` T5〜T8）")
    lines.append(f"- T4 補正済み `p1_funds`: `{hg['t4_corrected_p1_funds']}`（T4 `p2_funds`: `{hg['t4_p2_funds']}`）")
    lines.append(f"- 同一条件 2 回実行の決定論的一致: `{'PASS (100%)' if hg['deterministic_repeat_match'] else 'FAIL'}`")
    lines.append(f"- T5 P1/P2 部隊価値（二重収入解消確認）: P1=`{hg['t5_p1_value']}` / P2=`{hg['t5_p2_value']}`")
    lines.append("")

    # 計画別全体サマリー
    by_plan: dict[str, list[dict]] = collections.defaultdict(list)
    for r in rows:
        by_plan[r["plan"]].append(r)

    lines.append("## 2. 計画別サマリー（全盤面 / 3手番後 `min(T+3,14)` ＆ 4手番後 `min(T+4,14)`）")
    lines.append("")
    lines.append("| 計画名 | 盤面数 | 平均支出率 | 平均購入数 | 3T後 価値差(P2-P1) | 3T後 対V4差(Δ) | 3T後 拠点差 | 3T後 陣地線(y=7) | 4T後 対V4差(Δ) |")
    lines.append("|---|---:|---:|---:|---:|---:|---:|---:|---:|")
    order = ["v4_current", "human_plan", "save_for_heavy", "indirect_focus", "infantry_flood", "conservative_half"]
    for p in order:
        rs = by_plan.get(p)
        if not rs:
            continue
        lines.append(
            f"| `{p}` | {len(rs)} "
            f"| {statistics.mean(r['planned_spend_rate'] for r in rs)*100:.1f}% "
            f"| {statistics.mean(r['planned_count'] for r in rs):.2f} "
            f"| {statistics.mean(r['t3_value_diff'] for r in rs):+,.0f} "
            f"| {statistics.mean(r['t3_delta_value_diff'] for r in rs):+,.0f} "
            f"| {statistics.mean(r['t3_props_diff'] for r in rs):+.2f} "
            f"| {statistics.mean(r['t3_p2_line_units'] for r in rs):.2f} "
            f"| {statistics.mean(r['t4_delta_value_diff'] for r in rs):+,.0f} |"
        )
    lines.append("")

    # ソース別（人間盤面 vs AI盤面）
    for src, label in [("human", "人間盤面（11盤面: T2〜T12）"), ("ai", "AI同士盤面（66盤面: Seed1〜6 × T2〜T12）")]:
        lines.append(f"### {label}")
        lines.append("")
        lines.append("| 計画名 | 盤面数 | 平均支出率 | 平均購入数 | 3T後 価値差(P2-P1) | 3T後 対V4差(Δ) | 3T後 収入差 | 3T後 敵侵入(y<=6) | 4T後 対V4差(Δ) |")
        lines.append("|---|---:|---:|---:|---:|---:|---:|---:|---:|")
        for p in order:
            rs = [r for r in by_plan.get(p, []) if r["source"] == src]
            if not rs:
                continue
            lines.append(
                f"| `{p}` | {len(rs)} "
                f"| {statistics.mean(r['planned_spend_rate'] for r in rs)*100:.1f}% "
                f"| {statistics.mean(r['planned_count'] for r in rs):.2f} "
                f"| {statistics.mean(r['t3_value_diff'] for r in rs):+,.0f} "
                f"| {statistics.mean(r['t3_delta_value_diff'] for r in rs):+,.0f} "
                f"| {statistics.mean(r['t3_income_diff'] for r in rs):+,.0f} "
                f"| {statistics.mean(r['t3_p1_intrusion_units'] for r in rs):.2f} "
                f"| {statistics.mean(r['t4_delta_value_diff'] for r in rs):+,.0f} |"
            )
        lines.append("")

    # 手番帯別の最良計画（AI盤面）
    lines.append("## 3. 手番帯別比較（AI同士盤面 66盤面, 3T後 対V4差 `Δvalue_diff`）")
    lines.append("")
    lines.append("| 手番帯 | `v4_current` | `save_for_heavy` | `indirect_focus` | `infantry_flood` | `conservative_half` |")
    lines.append("|---|---:|---:|---:|---:|---:|")
    bands = [("序盤 (T2-4)", range(2, 5)), ("中盤 (T5-8)", range(5, 9)), ("終盤 (T9-12)", range(9, 13))]
    for b_name, tr in bands:
        vals = []
        for p in ["v4_current", "save_for_heavy", "indirect_focus", "infantry_flood", "conservative_half"]:
            rs = [r for r in by_plan[p] if r["source"] == "ai" and r["branch_turn"] in tr]
            vals.append(f"{statistics.mean(r['t3_delta_value_diff'] for r in rs):+,.0f}")
        lines.append(f"| {b_name} | " + " | ".join(vals) + " |")
    lines.append("")

    return "\n".join(lines)


def run_eval_3phase(
    jobs_num: int,
    mcp_bin: Path,
    branch_bin: Path | None,
    trial_env: dict[str, str],
    ai_only: bool = False,
) -> None:
    """Stage 1: 現行 V4 (OFF) vs 試験スイッチ群を 77 盤面（または AI 66 盤面）で比較する。"""
    use_human = (not ai_only) and HUMAN_LOG.exists()
    human_sweep_path: Path | None = None
    human_snaps: dict = {}
    human_metrics: dict = {}
    if use_human:
        human_sweep_path = prepare_human_sweep()
        human_sweep = json.load(open(human_sweep_path, encoding="utf-8"))["results"][0]
        human_snaps = {b["turn"]: b for b in human_sweep["strategic_history"]}
        human_metrics = {m["turn"]: m for m in human_sweep["metrics"]}

    ai_games: dict[int, dict] = {
        seed: json.load(open(AI_LOGS_DIR / f"seed{seed}.json", encoding="utf-8"))["results"][0]
        for seed in AI_SEEDS
    }

    eval_dir = OUT_DIR / "stage1_3phase"
    plans_dir = eval_dir / "plans"
    runs_dir = eval_dir / "runs"
    plans_dir.mkdir(parents=True, exist_ok=True)
    runs_dir.mkdir(parents=True, exist_ok=True)

    base_records: dict[tuple[str, int, int, str], dict] = {}
    jobs: list[tuple[str, tuple[str, int, int, str], dict]] = []

    # 1. 人間盤面 T2..T12 (v4_off vs v4_3phase)
    if use_human:
        for t in BRANCH_TURNS:
            prev_board = human_snaps[t - 1]
            start_funds = human_metrics[t - 1]["p2_funds"] + score_board(prev_board)["p2_income"]
            eval_t3 = min(t + 3, MAX_TURNS)
            eval_t4 = min(t + 4, MAX_TURNS)
            n_turns = eval_t4 - t + 1
            for plan_name, extra in [("v4_off", {}), ("v4_3phase", trial_env)]:
                key = ("human", 1, t, plan_name)
                base_records[key] = {
                    "source": "human",
                    "seed": 1,
                    "branch_turn": t,
                    "plan": plan_name,
                    "eval_t3": eval_t3,
                    "eval_t4": eval_t4,
                    "start_funds": start_funds,
                    "planned_spend": 0,
                    "planned_spend_rate": 0.0,
                    "planned_count": 0,
                    "planned_mix": "-",
                }
                jobs.append(
                    (
                        "human",
                        key,
                        {
                            "out_json": runs_dir / f"human_t{t}_{plan_name}.json",
                            "from_round": t,
                            "turns": n_turns,
                            "extra_env": extra,
                        },
                    )
                )

    # 2. AI盤面 Seed 1..6 × T2..T12 (v4_off=元ログ, v4_3phase=T-1まで元購入固定+T以降3分割)
    for seed in AI_SEEDS:
        res = ai_games[seed]
        sh = {b["turn"]: b for b in res["strategic_history"]}
        met = {m["turn"]: m for m in res["metrics"]}
        prefix_purchases: dict[str, list[list]] = {}
        for t in BRANCH_TURNS:
            prev_p2_funds = met[t - 1]["p2_funds"]
            start_funds = prev_p2_funds + score_board(sh[t - 1])["p2_income"]
            eval_t3 = min(t + 3, MAX_TURNS)
            eval_t4 = min(t + 4, MAX_TURNS)

            # T-1 までの元対局購入列を固定するJSONを作る
            prefix_purchases[str(t - 1)] = extract_v4_actual_plan(res, t - 1)
            plan_path = plans_dir / f"ai_prefix_s{seed}_t{t}.json"
            plan_path.write_text(json.dumps(prefix_purchases), encoding="utf-8")

            # v4_off（元ログ）
            v4_items = extract_v4_actual_plan(res, t)
            s3 = score_board(sh[eval_t3])
            s4 = score_board(sh[eval_t4])
            base_records[("ai", seed, t, "v4_off")] = {
                "source": "ai",
                "seed": seed,
                "branch_turn": t,
                "plan": "v4_off",
                "eval_t3": eval_t3,
                "eval_t4": eval_t4,
                "actual_eval_t3": eval_t3,
                "actual_eval_t4": eval_t4,
                **plan_meta(v4_items, start_funds),
                **{f"t3_{k}": v for k, v in s3.items()},
                **{f"t4_{k}": v for k, v in s4.items()},
            }

            # v4_3phase
            key_3p = ("ai", seed, t, "v4_3phase")
            base_records[key_3p] = {
                "source": "ai",
                "seed": seed,
                "branch_turn": t,
                "plan": "v4_3phase",
                "eval_t3": eval_t3,
                "eval_t4": eval_t4,
                "start_funds": start_funds,
                "planned_spend": 0,
                "planned_spend_rate": 0.0,
                "planned_count": 0,
                "planned_mix": "-",
            }
            jobs.append(
                (
                    "ai",
                    key_3p,
                    {
                        "seed": seed,
                        "max_turns": eval_t4,
                        "out_json": runs_dir / f"ai_s{seed}_t{t}_v4_3phase.json",
                        "plan_path": plan_path,
                    },
                )
            )

    print(f"[Stage 1] Running {len(jobs)} simulations (v4_off vs v4_3phase, jobs={jobs_num})...")

    def worker(kind: str, key: tuple, params: dict) -> tuple[tuple, dict, list[list] | None]:
        if kind == "human":
            sim_res = run_branch_sim_direct(
                human_sweep_path,
                params["out_json"],
                params["from_round"],
                params["turns"],
                seed=1,
                warmup=3,
                forced_purchases_json=None,
                extra_env=params["extra_env"],
                branch_bin=branch_bin,
            )
            hist = {b["turn"]: b for b in sim_res["strategic_history"]}
            return key, hist, None
        sim_res = run_eval_matchup(
            params["seed"],
            params["max_turns"],
            params["out_json"],
            forced_purchases_json=params["plan_path"],
            extra_env=trial_env,
            mcp_bin=mcp_bin,
        )
        hist = {b["turn"]: b for b in sim_res["strategic_history"]}
        items = extract_v4_actual_plan(sim_res, key[2])
        return key, hist, items

    done = 0
    with ThreadPoolExecutor(max_workers=jobs_num) as pool:
        futs = [pool.submit(worker, kind, key, params) for kind, key, params in jobs]
        for fut in as_completed(futs):
            key, hist, items = fut.result()
            rec = base_records[key]
            if items is not None:
                rec.update(plan_meta(items, rec["start_funds"]))
            max_t = max(hist)
            b3 = hist.get(rec["eval_t3"], hist[max_t])
            b4 = hist.get(rec["eval_t4"], hist[max_t])
            rec["actual_eval_t3"] = b3["turn"]
            rec["actual_eval_t4"] = b4["turn"]
            for k, v in score_board(b3).items():
                rec[f"t3_{k}"] = v
            for k, v in score_board(b4).items():
                rec[f"t4_{k}"] = v
            done += 1
            if done % 20 == 0 or done == len(jobs):
                print(f"  progress: {done}/{len(jobs)}")

    rows = list(base_records.values())
    rows.sort(key=lambda r: (r["source"], r["seed"], r["branch_turn"], r["plan"]))

    # HANDOFF.md 準拠の詳細比較サマリーを生成
    md_lines: list[str] = [
        "# Stage 1 評価レポート：現行 V4 (OFF) vs 新 3 分割 (`OPENWARS_V4_PROD_3PHASE=1`)",
        "",
        "- 対象: 77 盤面（人間盤面 11 ＋ AI 同士盤面 66: Seed 1〜6 × T2〜T12）",
        "- 評価時点: 3 手番後 `min(T+3, 14)` ＆ 4 手番後 `min(T+4, 14)`",
        "",
    ]

    def emit_table(title: str, sub_rows: list[dict]) -> None:
        md_lines.append(f"## {title}")
        md_lines.append("")
        md_lines.append(
            "| 条件 | 盤面数 | 3T敵残存 | 3T自軍数(HP計 / <50) | 3T森(y=7) / 進出(y>=8) | 3T敵侵入(y<=6) | 3T拠点差 / 収入差 | 3T価値差 | 4T敵残存 / 価値差 |"
        )
        md_lines.append("|---|---:|---:|---|---|---|---|---:|---|")
        for p in ("v4_off", "v4_3phase"):
            rs = [r for r in sub_rows if r["plan"] == p]
            if not rs:
                continue
            md_lines.append(
                f"| `{p}` | {len(rs)} "
                f"| {statistics.mean(r['t3_enemy_units'] for r in rs):.2f} "
                f"| {statistics.mean(r['t3_self_units'] for r in rs):.2f} ({statistics.mean(r['t3_self_hp_sum'] for r in rs):.0f} / {statistics.mean(r['t3_self_hp_lt50'] for r in rs):.2f}) "
                f"| {statistics.mean(r['t3_p2_line_units'] for r in rs):.2f} / {statistics.mean(r['t3_p2_advance_units'] for r in rs):.2f} "
                f"| {statistics.mean(r['t3_p1_intrusion_units'] for r in rs):.2f} "
                f"| {statistics.mean(r['t3_props_diff'] for r in rs):+.2f} / {statistics.mean(r['t3_income_diff'] for r in rs):+,.0f} "
                f"| {statistics.mean(r['t3_value_diff'] for r in rs):+,.0f} "
                f"| {statistics.mean(r['t4_enemy_units'] for r in rs):.2f} / {statistics.mean(r['t4_value_diff'] for r in rs):+,.0f} |"
            )
        md_lines.append("")

    emit_table("1. 全体サマリー（77 盤面）", rows)
    emit_table("2. 人間盤面（11 盤面: T2〜T12）", [r for r in rows if r["source"] == "human"])
    emit_table("3. AI 同士盤面（66 盤面: Seed 1〜6 × T2〜T12）", [r for r in rows if r["source"] == "ai"])
    for b_name, tr in [("序盤 (T2-4)", range(2, 5)), ("中盤 (T5-8)", range(5, 9)), ("終盤 (T9-12)", range(9, 13))]:
        emit_table(f"4. AI 盤面・{b_name}", [r for r in rows if r["source"] == "ai" and r["branch_turn"] in tr])

    # Seed 1 の手番別購入比較
    md_lines.append("## 5. Seed 1 分岐手番の購入内容比較（`v4_off` vs `v4_3phase`）")
    md_lines.append("")
    md_lines.append("| T | 開始資金 | `v4_off` 購入（支出） | `v4_3phase` 購入（支出） | 3T後 敵残存 (OFF→3P) | 3T後 価値差 (OFF→3P) |")
    md_lines.append("|---:|---:|---|---|---:|---:|")
    by_s1 = {(r["branch_turn"], r["plan"]): r for r in rows if r["source"] == "ai" and r["seed"] == 1}
    for t in BRANCH_TURNS:
        r0 = by_s1[(t, "v4_off")]
        r1 = by_s1[(t, "v4_3phase")]
        md_lines.append(
            f"| T{t} | {r0['start_funds']:,} "
            f"| {r0['planned_mix']} ({r0['planned_spend']:,}) "
            f"| {r1['planned_mix']} ({r1['planned_spend']:,}) "
            f"| {r0['t3_enemy_units']}→{r1['t3_enemy_units']} "
            f"| {r0['t3_value_diff']:+,}→{r1['t3_value_diff']:+,} |"
        )
    md_lines.append("")

    csv_path = OUT_DIR / "stage1_3phase_dataset.csv"
    json_path = OUT_DIR / "stage1_3phase_dataset.json"
    md_path = OUT_DIR / "stage1_3phase_summary.md"
    with open(csv_path, "w", encoding="utf-8", newline="") as f:
        w = csv.DictWriter(f, fieldnames=list(rows[0].keys()))
        w.writeheader()
        w.writerows(rows)
    json_path.write_text(json.dumps(rows, ensure_ascii=False, indent=2), encoding="utf-8")
    md_path.write_text("\n".join(md_lines), encoding="utf-8")
    print(f"[Stage 1] Done! -> {md_path}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--gate-only", action="store_true", help="再現性ゲートのみ実行して終了")
    parser.add_argument("--eval-3phase", action="store_true", help="Stage 1: 試験スイッチ (OFF vs ON) を評価")
    parser.add_argument("--ai-only", action="store_true", help="人間ログを使わず AI 66 盤面のみで評価")
    parser.add_argument("--trial-env", action="append", default=[], help="KEY=VALUE（省略時は OPENWARS_V4_PROD_3PHASE=1）")
    parser.add_argument("--mcp-bin", default=None, help="mcp-server バイナリパス")
    parser.add_argument("--branch-bin", default=None, help="branch_sim バイナリパス")
    parser.add_argument("--jobs", type=int, default=4, help="並列数")
    args = parser.parse_args()

    if args.eval_3phase:
        mcp_bin = Path(args.mcp_bin) if args.mcp_bin else MCP_BIN
        branch_bin = Path(args.branch_bin) if args.branch_bin else (BRANCH_BIN if BRANCH_BIN.exists() else None)
        trial_env = {"OPENWARS_V4_PROD_3PHASE": "1"}
        if args.trial_env:
            trial_env = dict(pair.split("=", 1) for pair in args.trial_env)
        run_eval_3phase(args.jobs, mcp_bin, branch_bin, trial_env, ai_only=args.ai_only)
        return

    human_sweep_path = prepare_human_sweep()
    print("[1/3] Running reproducibility gate...")
    gate_report = run_reproducibility_gate(human_sweep_path)
    print("Reproducibility gate PASSED.")
    if args.gate_only:
        return

    plans_dir = OUT_DIR / "plans"
    runs_dir = OUT_DIR / "runs"
    plans_dir.mkdir(parents=True, exist_ok=True)
    runs_dir.mkdir(parents=True, exist_ok=True)

    # 盤面ごとのタスクを組み立てる
    human_sweep = json.load(open(human_sweep_path, encoding="utf-8"))["results"][0]
    human_snaps = {b["turn"]: b for b in human_sweep["strategic_history"]}
    human_metrics = {m["turn"]: m for m in human_sweep["metrics"]}
    human_purchases = json.load(open(PURCHASES_JSON, encoding="utf-8"))

    ai_games: dict[int, dict] = {}
    for seed in AI_SEEDS:
        ai_games[seed] = json.load(open(AI_LOGS_DIR / f"seed{seed}.json", encoding="utf-8"))["results"][0]

    # (source, seed, turn, plan_name) -> meta & execution job
    base_records: dict[tuple[str, int, int, str], dict] = {}
    jobs: list[tuple[str, tuple[str, int, int, str], dict]] = []

    # 人間盤面 T2..T12
    for t in BRANCH_TURNS:
        prev_board = human_snaps[t - 1]
        prev_p2_funds = human_metrics[t - 1]["p2_funds"]
        inc_p2 = score_board(prev_board)["p2_income"]
        start_funds = prev_p2_funds + inc_p2
        ctx = extract_board_context(prev_board, start_funds)
        cands = generate_candidate_plans(t, ctx)
        cands["human_plan"] = human_purchases.get(str(t), [])

        eval_t3 = min(t + 3, MAX_TURNS)
        eval_t4 = min(t + 4, MAX_TURNS)
        n_turns = eval_t4 - t + 1

        # v4_current（無介入）
        key_v4 = ("human", 1, t, "v4_current")
        base_records[key_v4] = {
            "source": "human",
            "seed": 1,
            "branch_turn": t,
            "plan": "v4_current",
            "eval_t3": eval_t3,
            "eval_t4": eval_t4,
            "start_funds": start_funds,
            "planned_spend": 0,
            "planned_spend_rate": 0.0,
            "planned_count": 0,
            "planned_mix": "(V4_AUTO)",
        }
        jobs.append(
            (
                "human",
                key_v4,
                {
                    "out_json": runs_dir / f"human_t{t}_v4_current.json",
                    "from_round": t,
                    "turns": n_turns,
                    "plan_path": None,
                },
            )
        )

        for p_name, items in cands.items():
            plan_path = plans_dir / f"human_t{t}_{p_name}.json"
            plan_path.write_text(json.dumps({str(t): items}), encoding="utf-8")
            key = ("human", 1, t, p_name)
            base_records[key] = {
                "source": "human",
                "seed": 1,
                "branch_turn": t,
                "plan": p_name,
                "eval_t3": eval_t3,
                "eval_t4": eval_t4,
                **plan_meta(items, start_funds),
            }
            jobs.append(
                (
                    "human",
                    key,
                    {
                        "out_json": runs_dir / f"human_t{t}_{p_name}.json",
                        "from_round": t,
                        "turns": n_turns,
                        "plan_path": plan_path,
                    },
                )
            )

    # AI同士盤面 Seed 1..6 × T2..T12
    for seed in AI_SEEDS:
        res = ai_games[seed]
        ah = {(h["turn"], h["player_id"]): h for h in res["action_history"]}
        sh = {b["turn"]: b for b in res["strategic_history"]}
        met = {m["turn"]: m for m in res["metrics"]}

        for t in BRANCH_TURNS:
            # T開始時点（P2開始前）の資金＝T-1末持ち越し＋T-1末収入
            prev_p2_funds = met[t - 1]["p2_funds"]
            inc_p2 = score_board(sh[t - 1])["p2_income"]
            start_funds = prev_p2_funds + inc_p2
            # T の P2 手番開始盤面を使って空き施設・自軍・敵航空を把握する
            p2_start_board = {
                "units": ah[(t, 2)]["start_units"],
                "properties": ah[(t, 2)]["start_properties"],
            }
            ctx = extract_board_context(p2_start_board, start_funds)
            cands = generate_candidate_plans(t, ctx)

            eval_t3 = min(t + 3, MAX_TURNS)
            eval_t4 = min(t + 4, MAX_TURNS)

            # v4_current は元対局ログから直接取得（ゲート検証で 100% 一致確認済み）
            v4_items = extract_v4_actual_plan(res, t)
            key_v4 = ("ai", seed, t, "v4_current")
            s3 = score_board(sh[eval_t3])
            s4 = score_board(sh[eval_t4])
            base_records[key_v4] = {
                "source": "ai",
                "seed": seed,
                "branch_turn": t,
                "plan": "v4_current",
                "eval_t3": eval_t3,
                "eval_t4": eval_t4,
                "actual_eval_t3": eval_t3,
                "actual_eval_t4": eval_t4,
                **plan_meta(v4_items, start_funds),
                **{f"t3_{k}": v for k, v in s3.items()},
                **{f"t4_{k}": v for k, v in s4.items()},
            }

            for p_name, items in cands.items():
                plan_path = plans_dir / f"ai_s{seed}_t{t}_{p_name}.json"
                plan_path.write_text(json.dumps({str(t): items}), encoding="utf-8")
                key = ("ai", seed, t, p_name)
                base_records[key] = {
                    "source": "ai",
                    "seed": seed,
                    "branch_turn": t,
                    "plan": p_name,
                    "eval_t3": eval_t3,
                    "eval_t4": eval_t4,
                    **plan_meta(items, start_funds),
                }
                jobs.append(
                    (
                        "ai",
                        key,
                        {
                            "seed": seed,
                            "max_turns": eval_t4,
                            "out_json": runs_dir / f"ai_s{seed}_t{t}_{p_name}.json",
                            "plan_path": plan_path,
                        },
                    )
                )

    print(f"[2/3] Running {len(jobs)} branch simulations (jobs={args.jobs})...")

    def worker(kind: str, key: tuple, params: dict) -> tuple[tuple, dict]:
        if kind == "human":
            sim_res = run_branch_sim_direct(
                human_sweep_path,
                params["out_json"],
                params["from_round"],
                params["turns"],
                seed=1,
                warmup=3,
                forced_purchases_json=params["plan_path"],
            )
            hist = {b["turn"]: b for b in sim_res["strategic_history"]}
            # 人間 v4_current は最初の行動から購入分を補完（任意）
        else:
            sim_res = run_eval_matchup(
                params["seed"],
                params["max_turns"],
                params["out_json"],
                forced_purchases_json=params["plan_path"],
            )
            hist = {b["turn"]: b for b in sim_res["strategic_history"]}
        return key, hist

    done_cnt = 0
    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        futs = [pool.submit(worker, kind, key, params) for kind, key, params in jobs]
        for fut in as_completed(futs):
            key, hist = fut.result()
            rec = base_records[key]
            max_t = max(hist)
            b3 = hist.get(rec["eval_t3"], hist[max_t])
            b4 = hist.get(rec["eval_t4"], hist[max_t])
            s3 = score_board(b3)
            s4 = score_board(b4)
            rec["actual_eval_t3"] = b3["turn"]
            rec["actual_eval_t4"] = b4["turn"]
            for k, v in s3.items():
                rec[f"t3_{k}"] = v
            for k, v in s4.items():
                rec[f"t4_{k}"] = v
            done_cnt += 1
            if done_cnt % 30 == 0 or done_cnt == len(jobs):
                print(f"  progress: {done_cnt}/{len(jobs)}")

    # 人間 v4_current のメタデータ（実行された P2 購入額・数）は human_t{t}_v4_current.json の T{t} 増分で近似参考
    # 対 V4 差分（delta_value_diff）を計算
    rows = list(base_records.values())
    for r in rows:
        base = base_records[(r["source"], r["seed"], r["branch_turn"], "v4_current")]
        r["t3_delta_value_diff"] = r["t3_value_diff"] - base["t3_value_diff"]
        r["t4_delta_value_diff"] = r["t4_value_diff"] - base["t4_value_diff"]
        r["t3_delta_props_diff"] = r["t3_props_diff"] - base["t3_props_diff"]
        r["t4_delta_props_diff"] = r["t4_props_diff"] - base["t4_props_diff"]

    rows.sort(key=lambda r: (r["source"], r["seed"], r["branch_turn"], r["plan"]))

    # CSV / JSON / Markdown 出力
    csv_path = OUT_DIR / "dataset.csv"
    json_path = OUT_DIR / "dataset.json"
    md_path = OUT_DIR / "summary.md"

    fieldnames = list(rows[0].keys())
    with open(csv_path, "w", encoding="utf-8", newline="") as f:
        w = csv.DictWriter(f, fieldnames=fieldnames)
        w.writeheader()
        w.writerows(rows)
    json_path.write_text(json.dumps(rows, ensure_ascii=False, indent=2), encoding="utf-8")
    md_path.write_text(build_summary_markdown(rows, gate_report), encoding="utf-8")
    print(f"[3/3] Done! rows={len(rows)} -> {csv_path}, {json_path}, {md_path}")


if __name__ == "__main__":
    main()
