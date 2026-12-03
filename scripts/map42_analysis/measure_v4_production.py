"""現行V4（自前生産）と人間ログ（battle_map42_v200_vs_human.jsonl）の生産実態を比較・計測するスクリプト。

手番ごと・兵種ごとに以下の4項目を集計し、Markdownサマリーを出力する。
1. 支出率（いくら使い、いくら持ち越したか）
2. 施設の稼働率（空き施設のうちいくつで生産したか ※首都からヘックス距離3マス以内）
3. 頭数と兵種構成
4. 買った部隊が最初に働いた手番（攻撃/占領）と、戦死した手番
"""

from __future__ import annotations

import collections
import csv
import glob
import json
import re
import statistics
from dataclasses import dataclass, field
from pathlib import Path

# リポジトリルート（worktree内の場合は worktree ルート、人間ログはメインリポジトリ側もフォールバック参照）
WORKTREE_ROOT = Path(__file__).resolve().parents[2]
MAIN_REPO_ROOT = (
    WORKTREE_ROOT.parents[1]
    if WORKTREE_ROOT.parent.name == ".tmp"
    else WORKTREE_ROOT
)

HUMAN_LOG_DEFAULT = MAIN_REPO_ROOT / "battle_map42_v200_vs_human.jsonl"
PURCHASES_JSON_DEFAULT = MAIN_REPO_ROOT / "purchases.json"
V4_GAMES_DIR_DEFAULT = (
    WORKTREE_ROOT
    / ".tmp"
    / "v4_prod_measure"
    / "full_game"
    / "games"
    / "v4_self_prod"
    / "map_42_V200-V4_r0"
)
OUT_MD_DEFAULT = (
    WORKTREE_ROOT / ".tmp" / "v4_prod_measure" / "production_comparison.md"
)
MAP42_CSV = WORKTREE_ROOT / "engine" / "src" / "resources" / "master_data" / "map" / "map_42.csv"
UNIT_CSV = WORKTREE_ROOT / "engine" / "src" / "resources" / "master_data" / "unit.csv"

P2_CAPITAL = (5, 3)
PRODUCTION_RANGE = 3
MAX_TURNS = 14

# 日本語ユニット名 <-> 英語UnitType名の対応（engine/src/resources/mod.rs 準拠）
UNIT_EN_TO_JA = {
    "Infantry": "軽歩兵",
    "Mech": "重歩兵",
    "Recon": "装甲車",
    "Tank": "軽戦車",
    "MdTank": "中戦車",
    "TankZ": "重戦車",
    "Artillery": "砲台",
    "LightSpGun": "軽自走砲",
    "HeavySpGun": "重自走砲",
    "Rockets": "ロケットランチャー",
    "AntiAir": "対空戦車",
    "Missiles": "対空ミサイル",
    "Fighter": "軽戦闘機",
    "HeavyFighter": "重戦闘機",
    "Bomber": "爆撃機",
    "Bcopters": "戦闘ヘリ",
    "TransportHelicopter": "輸送ヘリ",
    "Battleship": "戦艦",
    "Carrier": "空母",
    "Lander": "輸送船",
    "SupplyTruck": "補給輸送車",
}
UNIT_JA_TO_EN = {v: k for k, v in UNIT_EN_TO_JA.items()}

# 地形ID -> 英語地形タイプ（map_42.csv 準拠: 下2桁が地形ID、1=首都,2=都市,3=工場,4=空港,5=港）
LANDSCAPE_ID_TO_TYPE = {
    1: "Capital",
    2: "City",
    3: "Factory",
    4: "Airport",
    5: "Port",
}
GROUND_FACILITY_TYPES = {"Capital", "City", "Factory"}
AIR_FACILITY_TYPES = {"Airport"}
ALL_FACILITY_TYPES = GROUND_FACILITY_TYPES | AIR_FACILITY_TYPES | {"Port"}


def load_unit_costs() -> dict[str, int]:
    """unit.csv から英語UnitType名 -> コストの辞書を読み込む。"""
    costs: dict[str, int] = {}
    with open(UNIT_CSV, encoding="utf-8") as f:
        reader = csv.DictReader(f)
        for row in reader:
            ja_name = row["名前"].strip()
            cost = int(row["コスト"].strip())
            en_name = UNIT_JA_TO_EN.get(ja_name, ja_name)
            costs[en_name] = cost
    return costs


def load_map42_facilities() -> dict[tuple[int, int], str]:
    """map_42.csv から P2首都からヘックス距離3以内の生産施設座標 -> 地形タイプを読み込む。"""
    facilities: dict[tuple[int, int], str] = {}
    with open(MAP42_CSV, encoding="utf-8") as f:
        for y, line in enumerate(f):
            line = line.strip()
            if not line:
                continue
            for x, cell in enumerate(line.split(",")):
                code = int(cell.strip())
                terrain_id = code % 100
                t_type = LANDSCAPE_ID_TO_TYPE.get(terrain_id)
                if t_type in ALL_FACILITY_TYPES:
                    if hex_distance((x, y), P2_CAPITAL) <= PRODUCTION_RANGE:
                        facilities[(x, y)] = t_type
    return facilities


def offset_to_cube(x: int, y: int) -> tuple[int, int, int]:
    """odd-r オフセット座標をキューブ座標に変換する（engine/src/resources/grid.rs と同一）。"""
    q = x - (y - (y & 1)) // 2
    r = y
    return (q, r, -q - r)


def hex_distance(a: tuple[int, int], b: tuple[int, int]) -> int:
    """odd-r ヘックス距離を返す。"""
    aq, ar, as_ = offset_to_cube(a[0], a[1])
    bq, br, bs = offset_to_cube(b[0], b[1])
    return (abs(aq - bq) + abs(ar - br) + abs(as_ - bs)) // 2


def normalize_unit_type(name: str) -> str:
    """日本語名・英語名を英語UnitType名に正規化する。"""
    return UNIT_JA_TO_EN.get(name, name)


@dataclass
class ProducedUnitLife:
    """生産された1部隊の生涯追跡情報。"""

    unit_id: int
    unit_type: str
    produced_turn: int
    cost: int
    first_work_turn: int | None = None
    death_turn: int | None = None
    death_reason: str | None = None  # "combat" | "merged"


@dataclass
class TurnProdStats:
    """1局・1手番の生産関連指標。"""

    turn: int
    start_funds: int
    spent: int
    carryover: int
    income: int
    repair_or_other_delta: int
    empty_total: int
    empty_ground: int
    empty_air: int
    produced_total: int
    produced_ground: int
    produced_air: int
    alive_units_after: int
    unit_counts: collections.Counter[str] = field(default_factory=collections.Counter)


@dataclass
class GameAnalysis:
    """1局分の解析結果。"""

    label: str
    turns: dict[int, TurnProdStats]
    units: list[ProducedUnitLife]
    notes: list[str] = field(default_factory=list)


def analyze_human_log(
    jsonl_path: Path,
    purchases_json_path: Path,
    unit_costs: dict[str, int],
    range_facilities: dict[tuple[int, int], str],
) -> GameAnalysis:
    """人間対局JSONLログを解析する。"""
    records = [json.loads(line) for line in open(jsonl_path, encoding="utf-8")]
    snapshots: dict[tuple[int, int], dict] = {}
    events_by_turn_player: dict[tuple[int, int], list[dict]] = collections.defaultdict(list)
    for rec in records:
        ev = rec.get("event")
        key = (rec["turn"], rec["player"])
        if ev == "TurnSnapshot":
            snapshots[key] = rec
        else:
            events_by_turn_player[key].append(rec)

    # purchases.json との整合性確認
    notes: list[str] = []
    if purchases_json_path.exists():
        pj = json.load(open(purchases_json_path, encoding="utf-8"))
        mismatches = 0
        for t in range(1, MAX_TURNS + 1):
            ev_prods = sorted(
                [e["x"], e["y"], e["unit_type"]]
                for e in events_by_turn_player[(t, 2)]
                if e.get("event") == "UnitProduced"
            )
            pj_prods = sorted(pj.get(str(t), []))
            if ev_prods != pj_prods:
                mismatches += 1
        notes.append(f"purchases.json との生産一致確認: 不一致ターン数={mismatches}")

    turns_out: dict[int, TurnProdStats] = {}
    all_units: list[ProducedUnitLife] = []

    for t in range(1, MAX_TURNS + 1):
        snap_p2 = snapshots[(t, 2)]
        start_funds = dict(snap_p2["players_funds"])[2]

        # 手番終了直後（生産直後）のスナップショット: T14以外は次ターンP1開始時点を使う
        if (t + 1, 1) in snapshots:
            after_snap = snapshots[(t + 1, 1)]
            carryover = dict(after_snap["players_funds"])[2]
            after_units = after_snap["units"]
            after_props = after_snap["properties"]
        else:
            # T14 終了時はイベントから盤面を更新（T14は生産0）
            after_units = [dict(u) for u in snap_p2["units"]]
            after_props = [dict(p) for p in snap_p2["properties"]]
            unit_pos = {u["entity_index"]: u for u in after_units}
            prop_map = {(p["x"], p["y"]): p for p in after_props}
            for e in events_by_turn_player[(t, 2)]:
                ev = e.get("event")
                if ev == "UnitMoved" and e["entity"] in unit_pos:
                    unit_pos[e["entity"]]["x"], unit_pos[e["entity"]]["y"] = e["to"]
                elif ev == "UnitDestroyed" and e["entity"] in unit_pos:
                    del unit_pos[e["entity"]]
                elif ev == "UnitMerged" and e["source"] in unit_pos:
                    del unit_pos[e["source"]]
                elif ev == "PropertyCaptured" and (e["x"], e["y"]) in prop_map:
                    prop_map[(e["x"], e["y"])]["owner"] = e["new_owner"]
                elif ev == "UnitProduced":
                    u = {
                        "entity_index": e["entity"],
                        "player": 2,
                        "unit_type": e["unit_type"],
                        "x": e["x"],
                        "y": e["y"],
                    }
                    unit_pos[e["entity"]] = u
            after_units = list(unit_pos.values())
            spent_tmp = sum(
                unit_costs[normalize_unit_type(e["unit_type"])]
                for e in events_by_turn_player[(t, 2)]
                if e.get("event") == "UnitProduced"
            )
            carryover = start_funds - spent_tmp

        p2_events = events_by_turn_player[(t, 2)]
        produced_events = [e for e in p2_events if e.get("event") == "UnitProduced"]
        spent = 0
        counts: collections.Counter[str] = collections.Counter()
        prod_coords: set[tuple[int, int]] = set()
        prod_ground = 0
        prod_air = 0

        for e in produced_events:
            ut = normalize_unit_type(e["unit_type"])
            cost = unit_costs[ut]
            spent += cost
            counts[ut] += 1
            coord = (e["x"], e["y"])
            prod_coords.add(coord)
            t_type = range_facilities.get(coord, "City")
            if t_type in AIR_FACILITY_TYPES:
                prod_air += 1
            else:
                prod_ground += 1

        # 生産直後の盤面で、空き施設＋今手番の生産施設を「生産に使えた空き施設」として数える
        occupied_after = {(u["x"], u["y"]) for u in after_units}
        prop_owner_after = {(p["x"], p["y"]): p["owner"] for p in after_props}
        empty_ground = 0
        empty_air = 0
        for coord, t_type in range_facilities.items():
            if prop_owner_after.get(coord) != 2:
                continue
            if coord not in occupied_after or coord in prod_coords:
                if t_type in AIR_FACILITY_TYPES:
                    empty_air += 1
                else:
                    empty_ground += 1

        # 収入見積もり（前ターン末の持ち越しとの差分から逆算は参考値）
        alive_p2 = sum(1 for u in after_units if u["player"] == 2)
        turns_out[t] = TurnProdStats(
            turn=t,
            start_funds=start_funds,
            spent=spent,
            carryover=carryover,
            income=0,
            repair_or_other_delta=start_funds - spent - carryover,
            empty_total=empty_ground + empty_air,
            empty_ground=empty_ground,
            empty_air=empty_air,
            produced_total=len(produced_events),
            produced_ground=prod_ground,
            produced_air=prod_air,
            alive_units_after=alive_p2,
            unit_counts=counts,
        )

    # 全イベントを時系列で1パス走査（ECSのentity再利用に備え、消滅時にactiveから外す）
    active_tracked: dict[int, ProducedUnitLife] = {}
    for rec in records:
        ev = rec.get("event")
        turn = rec["turn"]
        if ev == "UnitProduced" and rec.get("player") == 2:
            ut = normalize_unit_type(rec["unit_type"])
            life = ProducedUnitLife(
                unit_id=rec["entity"],
                unit_type=ut,
                produced_turn=turn,
                cost=unit_costs[ut],
            )
            all_units.append(life)
            active_tracked[rec["entity"]] = life
        elif ev == "UnitAttacked":
            att = rec["attacker"]
            if att in active_tracked and active_tracked[att].first_work_turn is None:
                active_tracked[att].first_work_turn = turn
        elif ev == "PropertyCaptureProgressed":
            uid = rec["unit"] & 0xFFFFFFFF
            if uid in active_tracked and active_tracked[uid].first_work_turn is None:
                active_tracked[uid].first_work_turn = turn
        elif ev == "UnitDestroyed":
            ent = rec["entity"]
            life = active_tracked.pop(ent, None)
            if life is not None and life.death_turn is None:
                life.death_turn = turn
                life.death_reason = "combat"
        elif ev == "UnitMerged":
            src = rec["source"]
            life = active_tracked.pop(src, None)
            if life is not None and life.death_turn is None:
                life.death_turn = turn
                life.death_reason = "merged"

    return GameAnalysis(label="Human", turns=turns_out, units=all_units, notes=notes)


def parse_pos(text: str) -> tuple[int, int]:
    """'GridPosition { x: 5, y: 3 }' から (5, 3) を抽出する。"""
    m = re.search(r"x:\s*(\d+),\s*y:\s*(\d+)", text)
    assert m is not None, f"Failed to parse pos from: {text}"
    return (int(m.group(1)), int(m.group(2)))


def analyze_v4_game(
    seed_path: Path,
    unit_costs: dict[str, int],
    range_facilities: dict[tuple[int, int], str],
) -> GameAnalysis:
    """V4 の1シード分のJSONログを解析する。"""
    raw = json.load(open(seed_path, encoding="utf-8"))
    res = raw["results"][0]
    ah = res["action_history"]
    metrics_by_turn = {m["turn"]: m for m in res["metrics"]}

    # (turn, player_id) -> action_history エントリ
    ah_idx: dict[tuple[int, int], int] = {
        (h["turn"], h["player_id"]): i for i, h in enumerate(ah)
    }

    turns_out: dict[int, TurnProdStats] = {}
    tracked: dict[int, ProducedUnitLife] = {}
    notes: list[str] = []
    prev_carryover = 0

    for t in range(1, MAX_TURNS + 1):
        idx = ah_idx.get((t, 2))
        if idx is None:
            break
        entry = ah[idx]
        # 次エントリ（次ターンP1開始）または final_state を手番終了直後盤面とする
        if idx + 1 < len(ah):
            after_units = ah[idx + 1]["start_units"]
            after_props = ah[idx + 1]["start_properties"]
        else:
            after_units = res["final_state"]["units"]
            after_props = res["final_state"]["properties"]

        before_p2_units = {u["unit_id"]: u for u in entry["start_units"] if u["player_id"] == 2}
        after_p2_units = {u["unit_id"]: u for u in after_units if u["player_id"] == 2}
        after_p2_by_pos = {(u["x"], u["y"]): u for u in after_p2_units.values()}

        # 前P1手番（t>=2）の間に戦死した P2 ユニットを検出
        if t >= 2 and (t, 1) in ah_idx:
            p1_start_p2 = {
                u["unit_id"]: u for u in ah[ah_idx[(t, 1)]]["start_units"] if u["player_id"] == 2
            }
            for uid in set(p1_start_p2) - set(before_p2_units):
                if uid in tracked and tracked[uid].death_turn is None:
                    tracked[uid].death_turn = t
                    tracked[uid].death_reason = "combat"

        # 今手番の購入コマンドを抽出
        actions = entry["actions"]
        prod_cmds = [a for a in actions if a.startswith("ProduceUnitCommand")]
        spent = 0
        counts: collections.Counter[str] = collections.Counter()
        prod_coords: set[tuple[int, int]] = set()
        prod_ground = 0
        prod_air = 0

        for cmd in prod_cmds:
            mx = re.search(r"target_x:\s*(\d+),\s*target_y:\s*(\d+),\s*unit_type:\s*(\w+)", cmd)
            assert mx is not None, f"Failed to parse ProduceUnitCommand: {cmd}"
            tx, ty, ut_raw = int(mx.group(1)), int(mx.group(2)), mx.group(3)
            ut = normalize_unit_type(ut_raw)
            cost = unit_costs[ut]
            spent += cost
            counts[ut] += 1
            coord = (tx, ty)
            prod_coords.add(coord)
            t_type = range_facilities.get(coord, "City")
            if t_type in AIR_FACILITY_TYPES:
                prod_air += 1
            else:
                prod_ground += 1
            u_obj = after_p2_by_pos.get(coord)
            if u_obj is not None:
                tracked[u_obj["unit_id"]] = ProducedUnitLife(
                    unit_id=u_obj["unit_id"],
                    unit_type=ut,
                    produced_turn=t,
                    cost=cost,
                )
            else:
                notes.append(f"T{t} 生産ユニット座標 {coord} が直後盤面で見つからず")

        # 既存追跡ユニットの稼働（Attack / Capture）と手番内消滅（Merge / 反撃死）
        merge_count = sum(1 for a in actions if a.startswith("Merge"))
        disappeared_in_p2 = set(before_p2_units) - set(after_p2_units)
        work_coords: list[tuple[int, int]] = []
        attack_count = 0
        for a in actions:
            if a.startswith("Attack"):
                work_coords.append(parse_pos(a))
                attack_count += 1
            elif a.startswith("Capture"):
                work_coords.append(parse_pos(a))

        for pos in work_coords:
            u_obj = after_p2_by_pos.get(pos)
            if u_obj is not None:
                uid = u_obj["unit_id"]
                if uid in tracked and tracked[uid].first_work_turn is None:
                    tracked[uid].first_work_turn = t

        # P2手番中に消えたユニットを合流消滅と反撃死に分類
        if disappeared_in_p2:
            # Merge が1件以上ある場合、まず HP が低く同種が盤面に残っているものを合流元候補とする
            disappeared_list = sorted(
                disappeared_in_p2, key=lambda uid: before_p2_units[uid]["hp"]
            )
            merged_assigned = 0
            for uid in disappeared_list:
                if merged_assigned < merge_count:
                    merged_assigned += 1
                    if uid in tracked and tracked[uid].death_turn is None:
                        tracked[uid].death_turn = t
                        tracked[uid].death_reason = "merged"
                else:
                    if uid in tracked and tracked[uid].death_turn is None:
                        if tracked[uid].first_work_turn is None and attack_count > 0:
                            tracked[uid].first_work_turn = t
                        tracked[uid].death_turn = t
                        tracked[uid].death_reason = "combat"

        # 施設稼働率の分母（生産直後に空き OR 今手番に生産した施設）
        occupied_after = {(u["x"], u["y"]) for u in after_units}
        prop_owner_after = {(p["x"], p["y"]): p["owner"] for p in after_props}
        empty_ground = 0
        empty_air = 0
        for coord, t_type in range_facilities.items():
            if prop_owner_after.get(coord) != 2:
                continue
            if coord not in occupied_after or coord in prod_coords:
                if t_type in AIR_FACILITY_TYPES:
                    empty_air += 1
                else:
                    empty_ground += 1

        # 資金計算
        m_cur = metrics_by_turn[t]
        carryover = m_cur["p2_funds"]
        if t == 1:
            income = 8000
            start_funds = 8000
        else:
            income = metrics_by_turn[t - 1]["p2_obj"]["income_per_turn"]
            start_funds = prev_carryover + income
        prev_carryover = carryover

        turns_out[t] = TurnProdStats(
            turn=t,
            start_funds=start_funds,
            spent=spent,
            carryover=carryover,
            income=income,
            repair_or_other_delta=start_funds - spent - carryover,
            empty_total=empty_ground + empty_air,
            empty_ground=empty_ground,
            empty_air=empty_air,
            produced_total=len(prod_cmds),
            produced_ground=prod_ground,
            produced_air=prod_air,
            alive_units_after=len(after_p2_units),
            unit_counts=counts,
        )

    return GameAnalysis(
        label=seed_path.stem,
        turns=turns_out,
        units=list(tracked.values()),
        notes=notes,
    )


def format_unit_mix(counts: collections.Counter[str], n_games: int = 1) -> str:
    """兵種構成を簡潔な文字列に整形する。"""
    if not counts:
        return "-"
    parts = []
    for ut, cnt in sorted(counts.items(), key=lambda x: (-x[1], x[0])):
        ja = UNIT_EN_TO_JA.get(ut, ut)
        if n_games == 1:
            parts.append(f"{ja}×{cnt}")
        else:
            parts.append(f"{ja} {cnt / n_games:.1f}")
    return ", ".join(parts)


def summarize_lifecycle(units: list[ProducedUnitLife]) -> dict[str, float | int | None]:
    """部隊リストから初回稼働リードタイム・未稼働率・戦死率・平均戦死ターンを集計する。"""
    total = len(units)
    if total == 0:
        return {
            "count": 0,
            "worked": 0,
            "never_worked_pct": 0.0,
            "avg_first_work_turn": None,
            "avg_lead_time": None,
            "combat_deaths": 0,
            "combat_death_pct": 0.0,
            "merged_count": 0,
            "avg_death_turn": None,
        }
    worked = [u for u in units if u.first_work_turn is not None]
    combat_dead = [u for u in units if u.death_reason == "combat" and u.death_turn is not None]
    merged = [u for u in units if u.death_reason == "merged"]
    return {
        "count": total,
        "worked": len(worked),
        "never_worked_pct": (total - len(worked)) * 100.0 / total,
        "avg_first_work_turn": (
            statistics.mean(u.first_work_turn for u in worked) if worked else None
        ),
        "avg_lead_time": (
            statistics.mean(u.first_work_turn - u.produced_turn for u in worked)
            if worked
            else None
        ),
        "combat_deaths": len(combat_dead),
        "combat_death_pct": len(combat_dead) * 100.0 / total,
        "merged_count": len(merged),
        "avg_death_turn": (
            statistics.mean(u.death_turn for u in combat_dead) if combat_dead else None
        ),
    }


def fmt_opt(val: float | None, fmt: str = ".2f", suffix: str = "") -> str:
    """None を '-' に整形する。"""
    if val is None:
        return "-"
    return f"{val:{fmt}}{suffix}"


def build_markdown_report(human: GameAnalysis, v4_games: list[GameAnalysis], unit_costs: dict[str, int]) -> str:
    """人間 vs V4（12 seed）の比較Markdownレポートを生成する。"""
    n_v4 = len(v4_games)
    lines: list[str] = []
    lines.append("# 生産ロジック改善 手順1：現行V4の購入実態計測レポート")
    lines.append("")
    lines.append("- **比較対象**:")
    lines.append("  - **人間**: `battle_map42_v200_vs_human.jsonl`（map_42, hex, P2後攻, 1局）")
    lines.append(f"  - **現行V4（自前生産）**: `ivkBReSCPcLST_cp` + `OPENWARS_UNIFIED_PRODUCTION=1`（`OPENWARS_FORCED_PURCHASES` なし, map_42, hex, P2後攻, {n_v4} seeds）")
    lines.append("- **前提ルール**: 生産は自軍首都 `(5, 3)` からヘックス距離 3 マス以内の拠点のみ可能（地上施設最大12＋空港2＝計14箇所）。")
    lines.append("")

    # 1. 全体サマリー
    h_spent = sum(s.spent for s in human.turns.values())
    h_prod = sum(s.produced_total for s in human.turns.values())
    h_empty = sum(s.empty_total for s in human.turns.values())
    h_empty_g = sum(s.empty_ground for s in human.turns.values())
    h_prod_g = sum(s.produced_ground for s in human.turns.values())
    h_empty_a = sum(s.empty_air for s in human.turns.values())
    h_prod_a = sum(s.produced_air for s in human.turns.values())
    h_carry_avg = statistics.mean(s.carryover for s in human.turns.values())
    h_spend_rates = [s.spent / s.start_funds * 100 for s in human.turns.values() if s.start_funds > 0]
    h_life = summarize_lifecycle(human.units)

    v_spent = sum(s.spent for g in v4_games for s in g.turns.values()) / n_v4
    v_prod = sum(s.produced_total for g in v4_games for s in g.turns.values()) / n_v4
    v_empty = sum(s.empty_total for g in v4_games for s in g.turns.values()) / n_v4
    v_empty_g = sum(s.empty_ground for g in v4_games for s in g.turns.values()) / n_v4
    v_prod_g = sum(s.produced_ground for g in v4_games for s in g.turns.values()) / n_v4
    v_empty_a = sum(s.empty_air for g in v4_games for s in g.turns.values()) / n_v4
    v_prod_a = sum(s.produced_air for g in v4_games for s in g.turns.values()) / n_v4
    v_carry_avg = statistics.mean(s.carryover for g in v4_games for s in g.turns.values())
    v_spend_rates = [
        s.spent / s.start_funds * 100
        for g in v4_games
        for s in g.turns.values()
        if s.start_funds > 0
    ]
    v_life = summarize_lifecycle([u for g in v4_games for u in g.units])

    lines.append("## 1. 全体サマリー（1局あたり / 14ターン計）")
    lines.append("")
    lines.append("| 指標 | 人間 (1局) | 現行V4 (12 seed平均) | 差分 (V4 - 人間) |")
    lines.append("|---|---:|---:|---:|")
    lines.append(f"| 総購入金額 | {h_spent:,} | {v_spent:,.0f} | {v_spent - h_spent:+,.0f} |")
    lines.append(f"| 平均手番支出率（支出/開始資金） | {statistics.mean(h_spend_rates):.1f}% | {statistics.mean(v_spend_rates):.1f}% | {statistics.mean(v_spend_rates) - statistics.mean(h_spend_rates):+.1f}pt |")
    lines.append(f"| 平均持ち越し資金（毎ターン末） | {h_carry_avg:,.0f} | {v_carry_avg:,.0f} | {v_carry_avg - h_carry_avg:+,.0f} |")
    lines.append(f"| 総購入体数 | {h_prod} 体 | {v_prod:.2f} 体 | {v_prod - h_prod:+.2f} 体 |")
    lines.append(f"| 平均単価（総支出 / 総体数） | {h_spent / h_prod:,.0f} | {v_spent / v_prod:,.0f} | {v_spent / v_prod - h_spent / h_prod:+,.0f} |")
    lines.append(f"| 施設稼働率（全体: 生産/空き） | {h_prod}/{h_empty} ({h_prod*100/h_empty:.1f}%) | {v_prod:.1f}/{v_empty:.1f} ({v_prod*100/v_empty:.1f}%) | {v_prod*100/v_empty - h_prod*100/h_empty:+.1f}pt |")
    lines.append(f"| 施設稼働率（地上のみ: 生産/空き） | {h_prod_g}/{h_empty_g} ({h_prod_g*100/h_empty_g:.1f}%) | {v_prod_g:.1f}/{v_empty_g:.1f} ({v_prod_g*100/v_empty_g:.1f}%) | {v_prod_g*100/v_empty_g - h_prod_g*100/h_empty_g:+.1f}pt |")
    lines.append(f"| 施設稼働率（空港のみ: 生産/空き） | {h_prod_a}/{h_empty_a} ({h_prod_a*100/h_empty_a:.1f}%) | {v_prod_a:.1f}/{v_empty_a:.1f} ({v_prod_a*100/v_empty_a:.1f}%) | {v_prod_a*100/v_empty_a - h_prod_a*100/h_empty_a:+.1f}pt |")
    lines.append(f"| T14終了時 生存自軍数 | {human.turns[14].alive_units_after} 体 | {statistics.mean(g.turns[14].alive_units_after for g in v4_games):.2f} 体 | {statistics.mean(g.turns[14].alive_units_after for g in v4_games) - human.turns[14].alive_units_after:+.2f} 体 |")
    lines.append(f"| 初回稼働リードタイム平均（稼働手番 - 購入手番） | {fmt_opt(h_life['avg_lead_time'])} T | {fmt_opt(v_life['avg_lead_time'])} T | {v_life['avg_lead_time'] - h_life['avg_lead_time']:+.2f} T |")
    lines.append(f"| 未稼働率（一度も攻撃/占領せず終了・消滅） | {h_life['never_worked_pct']:.1f}% | {v_life['never_worked_pct']:.1f}% | {v_life['never_worked_pct'] - h_life['never_worked_pct']:+.1f}pt |")
    lines.append(f"| 戦死率（戦闘による消滅、合流除く） | {h_life['combat_death_pct']:.1f}% | {v_life['combat_death_pct']:.1f}% | {v_life['combat_death_pct'] - h_life['combat_death_pct']:+.1f}pt |")
    lines.append(f"| 平均戦死ターン（戦死部隊のみ） | {fmt_opt(h_life['avg_death_turn'])} T | {fmt_opt(v_life['avg_death_turn'])} T | {v_life['avg_death_turn'] - h_life['avg_death_turn']:+.2f} T |")
    lines.append("")

    # 2. 手番別比較表（1. 支出率・2. 施設稼働率）
    lines.append("## 2. 手番別比較：支出率・施設稼働率")
    lines.append("")
    lines.append("※ V4 の開始資金は「前手番末持ち越し＋ターン開始時拠点収入」で算出（`開始資金 - 支出 - 持ち越し` の差は修理費等）。")
    lines.append("")
    lines.append("| T | 人間 開始資金→支出 (支出率 / 繰越) | V4 開始資金→支出 (支出率 / 繰越) | 人間 生産/空き (稼働率) | V4 生産/空き (稼働率) |")
    lines.append("|---:|---|---|---|---|")
    for t in range(1, MAX_TURNS + 1):
        hs = human.turns[t]
        vs_list = [g.turns[t] for g in v4_games]
        h_rate = (hs.spent * 100 / hs.start_funds) if hs.start_funds > 0 else 0.0
        v_start = statistics.mean(s.start_funds for s in vs_list)
        v_sp = statistics.mean(s.spent for s in vs_list)
        v_car = statistics.mean(s.carryover for s in vs_list)
        v_rate = (v_sp * 100 / v_start) if v_start > 0 else 0.0
        h_fac_rate = (hs.produced_total * 100 / hs.empty_total) if hs.empty_total > 0 else 0.0
        v_pr = statistics.mean(s.produced_total for s in vs_list)
        v_em = statistics.mean(s.empty_total for s in vs_list)
        v_fac_rate = (v_pr * 100 / v_em) if v_em > 0 else 0.0
        lines.append(
            f"| T{t} | {hs.start_funds:,}→{hs.spent:,} ({h_rate:.0f}% / 残{hs.carryover:,}) "
            f"| {v_start:,.0f}→{v_sp:,.0f} ({v_rate:.0f}% / 残{v_car:,.0f}) "
            f"| {hs.produced_total}/{hs.empty_total} ({h_fac_rate:.0f}%) "
            f"| {v_pr:.1f}/{v_em:.1f} ({v_fac_rate:.0f}%) |"
        )
    lines.append("")

    # 3. 手番別比較表（3. 頭数・兵種構成・生存数）
    lines.append("## 3. 手番別比較：頭数・兵種構成・手番末生存数")
    lines.append("")
    lines.append("| T | 人間 購入数(生存) | V4 購入数(生存) | 人間 購入兵種 | V4 購入兵種（12局平均体数） |")
    lines.append("|---:|---:|---:|---|---|")
    for t in range(1, MAX_TURNS + 1):
        hs = human.turns[t]
        vs_list = [g.turns[t] for g in v4_games]
        v_pr = statistics.mean(s.produced_total for s in vs_list)
        v_al = statistics.mean(s.alive_units_after for s in vs_list)
        v_mix: collections.Counter[str] = collections.Counter()
        for s in vs_list:
            v_mix.update(s.unit_counts)
        lines.append(
            f"| T{t} | {hs.produced_total} ({hs.alive_units_after}) "
            f"| {v_pr:.1f} ({v_al:.1f}) "
            f"| {format_unit_mix(hs.unit_counts, 1)} "
            f"| {format_unit_mix(v_mix, n_v4)} |"
        )
    lines.append("")

    # 4. 手番別比較表（4. 購入手番別の初回稼働・戦死）
    lines.append("## 4. 手番別比較：買った部隊の初回稼働手番と戦死手番")
    lines.append("")
    lines.append("| 購入T | 人間 体数 | 人間 初回稼働T (差) | 人間 未稼働率 | 人間 戦死率 (平均戦死T) | V4 体数 | V4 初回稼働T (差) | V4 未稼働率 | V4 戦死率 (平均戦死T) |")
    lines.append("|---:|---:|---|---:|---|---:|---|---:|---|")
    for t in range(1, MAX_TURNS + 1):
        hu = [u for u in human.units if u.produced_turn == t]
        vu = [u for g in v4_games for u in g.units if u.produced_turn == t]
        hl = summarize_lifecycle(hu)
        vl = summarize_lifecycle(vu)
        h_w = (
            f"T{hl['avg_first_work_turn']:.1f} (+{hl['avg_lead_time']:.1f})"
            if hl["avg_first_work_turn"] is not None
            else "-"
        )
        v_w = (
            f"T{vl['avg_first_work_turn']:.1f} (+{vl['avg_lead_time']:.1f})"
            if vl["avg_first_work_turn"] is not None
            else "-"
        )
        h_d = (
            f"{hl['combat_death_pct']:.0f}% (T{hl['avg_death_turn']:.1f})"
            if hl["avg_death_turn"] is not None
            else f"{hl['combat_death_pct']:.0f}% (-)"
        )
        v_d = (
            f"{vl['combat_death_pct']:.0f}% (T{vl['avg_death_turn']:.1f})"
            if vl["avg_death_turn"] is not None
            else f"{vl['combat_death_pct']:.0f}% (-)"
        )
        lines.append(
            f"| T{t} | {hl['count']} | {h_w} | {hl['never_worked_pct']:.0f}% | {h_d} "
            f"| {vl['count']/n_v4:.1f} | {v_w} | {vl['never_worked_pct']:.0f}% | {v_d} |"
        )
    lines.append("")

    # 5. 兵種別の購入構成と生涯パフォーマンス
    lines.append("## 5. 兵種別の購入構成・稼働・戦死比較（全14ターン合計）")
    lines.append("")
    all_types = sorted(
        {u.unit_type for u in human.units} | {u.unit_type for g in v4_games for u in g.units},
        key=lambda ut: -unit_costs.get(ut, 0),
    )
    lines.append("| 兵種 (単価) | 人間 体数(構成比) | 人間 支出(割合) | 人間 リードT / 未稼働 / 戦死 | V4 平均体数(構成比) | V4 平均支出(割合) | V4 リードT / 未稼働 / 戦死 |")
    lines.append("|---|---:|---:|---|---:|---:|---|")
    v_total_cnt = sum(len(g.units) for g in v4_games)
    for ut in all_types:
        ja = UNIT_EN_TO_JA.get(ut, ut)
        cost = unit_costs.get(ut, 0)
        hu = [u for u in human.units if u.unit_type == ut]
        vu = [u for g in v4_games for u in g.units if u.unit_type == ut]
        hl = summarize_lifecycle(hu)
        vl = summarize_lifecycle(vu)
        h_c = len(hu)
        v_c = len(vu) / n_v4
        h_sp = h_c * cost
        v_sp = v_c * cost
        h_perf = (
            f"+{hl['avg_lead_time']:.1f}T / {hl['never_worked_pct']:.0f}% / {hl['combat_death_pct']:.0f}%"
            if hl["count"] > 0 and hl["avg_lead_time"] is not None
            else (f"- / {hl['never_worked_pct']:.0f}% / {hl['combat_death_pct']:.0f}%" if hl["count"] > 0 else "-")
        )
        v_perf = (
            f"+{vl['avg_lead_time']:.1f}T / {vl['never_worked_pct']:.0f}% / {vl['combat_death_pct']:.0f}%"
            if vl["count"] > 0 and vl["avg_lead_time"] is not None
            else (f"- / {vl['never_worked_pct']:.0f}% / {vl['combat_death_pct']:.0f}%" if vl["count"] > 0 else "-")
        )
        lines.append(
            f"| {ja} `{ut}` ({cost:,}) "
            f"| {h_c} ({h_c*100/len(human.units):.1f}%) | {h_sp:,} ({h_sp*100/h_spent:.1f}%) | {h_perf} "
            f"| {v_c:.2f} ({len(vu)*100/v_total_cnt:.1f}%) | {v_sp:,.0f} ({v_sp*100/v_spent:.1f}%) | {v_perf} |"
        )
    lines.append("")

    # 6. 整合性メモ
    lines.append("## 6. データ整合性チェック")
    lines.append("")
    for note in human.notes:
        lines.append(f"- [Human] {note}")
    v4_notes = [f"{g.label}: {n}" for g in v4_games for n in g.notes]
    lines.append(f"- [V4] 解析対象シード数: {n_v4}、ユニット特定エラー数: {len(v4_notes)}")
    if v4_notes:
        for vn in v4_notes[:10]:
            lines.append(f"  - {vn}")
    lines.append("")

    return "\n".join(lines)


def main() -> None:
    """計測を実行し、Markdownレポートを出力する。"""
    unit_costs = load_unit_costs()
    range_facilities = load_map42_facilities()

    human = analyze_human_log(
        HUMAN_LOG_DEFAULT, PURCHASES_JSON_DEFAULT, unit_costs, range_facilities
    )
    seed_files = sorted(
        V4_GAMES_DIR_DEFAULT.glob("seed*.json"),
        key=lambda p: int(re.search(r"seed(\d+)", p.stem).group(1)),
    )
    assert seed_files, f"V4 seed JSON not found in {V4_GAMES_DIR_DEFAULT}"
    v4_games = [analyze_v4_game(p, unit_costs, range_facilities) for p in seed_files]

    report = build_markdown_report(human, v4_games, unit_costs)
    OUT_MD_DEFAULT.parent.mkdir(parents=True, exist_ok=True)
    OUT_MD_DEFAULT.write_text(report, encoding="utf-8")
    print(f"Wrote report to: {OUT_MD_DEFAULT}")


if __name__ == "__main__":
    main()
