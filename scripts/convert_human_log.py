"""人間プレイのイベントログ（`.jsonl`）を `scripts/run_branch_sim.py` 入力用 JSON へ変換する。

元のログは移動・攻撃・生産などのイベントを 1 行ずつ記録した JSONL 形式である。
`engine/tests/branch_sim.rs`（`scripts/run_branch_sim.py`）は、AI 対戦結果と同じ
`{"results": [{"strategic_history": [...], "metrics": [...]}]}` 形式の `seed<N>.json` を読むため、
最終ランの `TurnSnapshot` と積載・破壊イベントから各ラウンド終了時点の盤面を復元する。

使用例:
    uv run python scripts/convert_human_log.py ^
        --input battle_map20_v200_vs_human.jsonl ^
        --output .tmp/human_map20/seed0.json ^
        --map map_20
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

# 英語のユニット種別名（JSONL ログ）→ 日本語名（UnitType::as_str() / branch_sim 入力仕様）
EN_TO_JA: dict[str, str] = {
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
    "Missile": "対空ミサイル",
    "SupplyTruck": "補給輸送車",
    "Fighter": "軽戦闘機",
    "HeavyFighter": "重戦闘機",
    "Bomber": "爆撃機",
    "Bcopters": "戦闘ヘリ",
    "BattleCopter": "戦闘ヘリ",
    "TransportCopter": "輸送ヘリ",
    "TransportHelicopter": "輸送ヘリ",
    "Lander": "輸送船",
    "Battleship": "戦艦",
    "Carrier": "空母",
}


def extract_last_run(events: list[dict]) -> list[dict]:
    """ログ内に序盤のやり直しが含まれる場合、最後のゲーム開始位置以降を返す。"""
    last_start = 0
    for i, ev in enumerate(events):
        if (
            ev.get("turn") == 1
            and ev.get("player") == 1
            and ev.get("event") == "UnitProduced"
            and i > 0
            and events[i - 1].get("turn", 0) > 1
        ):
            last_start = i
    return events[last_start:]


def extract_player_funds(players_funds: object, player_id: int) -> int:
    """`players_funds`（`[[1, 26000], [2, 26000]]` または `{ "1": 26000 }` 等）から整数資金を取り出す。"""
    if isinstance(players_funds, list):
        for entry in players_funds:
            if isinstance(entry, list) and len(entry) >= 2 and entry[0] == player_id:
                return int(entry[1])
        idx = player_id - 1
        if 0 <= idx < len(players_funds) and isinstance(players_funds[idx], (int, float)):
            return int(players_funds[idx])
    elif isinstance(players_funds, dict):
        val = players_funds.get(str(player_id), players_funds.get(player_id, 0))
        return int(val)
    return 0


def with_cargo(snap: dict, loaded_by: dict[int, int], last_seen: dict[int, dict]) -> dict:
    """TurnSnapshot に、載っていない積載中の部隊を補う（輸送車の位置に、最後に見えたときの兵種・HPで置く）。"""
    present = {u["entity_index"]: u for u in snap["units"]}
    extra = []
    for cargo_id, transport_id in loaded_by.items():
        transport = present.get(transport_id)
        seen = last_seen.get(cargo_id)
        if cargo_id in present or transport is None or seen is None:
            continue
        extra.append({**seen, "x": transport["x"], "y": transport["y"], "player": transport["player"]})
    if not extra:
        return snap
    return {**snap, "units": snap["units"] + extra}


def convert_jsonl_to_branch_sim(
    input_path: Path,
    map_name: str = "map_20",
    seed: int = 0,
) -> dict:
    """JSONL イベントログを読み込み、`branch_sim` 用の辞書データを組み立てる。"""
    with input_path.open(encoding="utf-8") as f:
        all_events = [json.loads(line) for line in f if line.strip()]

    events = extract_last_run(all_events)
    max_snapshot_turn = max(
        (ev["turn"] for ev in events if ev.get("event") == "TurnSnapshot"),
        default=0,
    )

    loaded_by: dict[int, int] = {}
    # 積載中の部隊は TurnSnapshot に載らないので、最後に盤面で見えたときの記録を持っておく
    last_seen: dict[int, dict] = {}
    round_end_snaps: dict[int, tuple[dict, dict[int, int]]] = {}
    # TurnSnapshot(turn=r, player=2) の P1 資金は、P1 ターン r 終了後かつターン r+1 の収入加算前の残高。
    p1_round_end_funds: dict[int, int] = {}
    for ev in events:
        kind = ev.get("event")
        if kind == "TurnSnapshot":
            for u in ev["units"]:
                last_seen[u["entity_index"]] = u
        if kind == "UnitLoaded":
            loaded_by[ev["cargo"]] = ev["transport"]
        elif kind == "UnitUnloaded":
            loaded_by.pop(ev["cargo"], None)
        elif kind == "UnitDestroyed":
            entity = ev.get("entity")
            loaded_by.pop(entity, None)
            for cargo_id, transport_id in list(loaded_by.items()):
                if transport_id == entity:
                    loaded_by.pop(cargo_id, None)
        elif kind == "TurnSnapshot":
            turn = ev["turn"]
            player = ev["player"]
            if player == 2:
                p1_round_end_funds[turn] = extract_player_funds(ev.get("players_funds", {}), 1)
            # P1(turn = r + 1) 開始時のスナップショット = ラウンド r 終了時点の盤面
            if player == 1 and turn >= 2:
                round_end_snaps[turn - 1] = (with_cargo(ev, loaded_by, last_seen), dict(loaded_by))
            # 最終ラウンドは次ラウンドの P1 開始が無いため、最終 P2 開始時点を補助として保持
            if turn == max_snapshot_turn and player == 2 and turn not in round_end_snaps:
                round_end_snaps[turn] = (with_cargo(ev, loaded_by, last_seen), dict(loaded_by))

    strategic_history = []
    metrics = []
    for round_num in sorted(round_end_snaps):
        snap, cargo_map = round_end_snaps[round_num]
        units = []
        for u in snap["units"]:
            uid = u["entity_index"]
            units.append(
                {
                    "unit_id": uid,
                    "player_id": u["player"],
                    "unit_type": EN_TO_JA.get(u["unit_type"], u["unit_type"]),
                    "x": u["x"],
                    "y": u["y"],
                    "hp": u["hp"],
                    "transporting_by": cargo_map.get(uid),
                }
            )
        props = [
            {
                "x": pr["x"],
                "y": pr["y"],
                "owner": pr["owner"],
                "capture_points": 200,
            }
            for pr in snap["properties"]
        ]
        strategic_history.append(
            {
                "turn": round_num,
                "round": round_num,
                "units": units,
                "properties": props,
            }
        )
        pf = snap.get("players_funds", {})
        metrics.append(
            {
                "turn": round_num,
                "p1_funds": p1_round_end_funds.get(round_num, extract_player_funds(pf, 1)),
                "p2_funds": extract_player_funds(pf, 2),
            }
        )

    return {
        "results": [
            {
                "seed": seed,
                "map": map_name,
                "strategic_history": strategic_history,
                "metrics": metrics,
            }
        ]
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--input",
        type=Path,
        default=Path("battle_map20_v200_vs_human.jsonl"),
        help="入力の人間プレイ JSONL ファイル",
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=Path(".tmp/human_map20/seed0.json"),
        help="出力先の seed<N>.json ファイルパス",
    )
    parser.add_argument("--map", default="map_20", help="マップ名 (例: map_20)")
    parser.add_argument("--seed", type=int, default=0, help="結果 JSON に記録する seed 番号")
    args = parser.parse_args()

    out_obj = convert_jsonl_to_branch_sim(args.input, map_name=args.map, seed=args.seed)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with args.output.open("w", encoding="utf-8") as f:
        json.dump(out_obj, f, ensure_ascii=False)

    history = out_obj["results"][0]["strategic_history"]
    turn_range = f"{history[0]['turn']}..{history[-1]['turn']}" if history else "empty"
    print(f"Saved {args.output}: rounds={len(history)} ({turn_range})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
