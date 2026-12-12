# 対局結果データの読み方と落とし穴

目次: 1. ファイルの種類 / 2. seed JSON の主な項目 / 3. 盤面の時点 / 4. 部隊・距離・兵種 / 5. よくある誤読

## 1. ファイルの種類

| 種類 | 置き場所 | 中身 |
|---|---|---|
| スイープの1局 | `<out>/games/<変種>/<map>_<実P1>-<実P2>_r<繰返し>/seed<N>.json` | `{"metadata": ..., "results": [1局]}`。`run_matchup_sweep.py` が完了ごとに書く |
| スイープの要約 | `<out>/summary.json`・`summary.md` | `metadata`（maps・seeds・subject・player_order・max_turns・variants{bin, env}）と条件別の勝敗・行動列ハッシュ |
| 分岐シミュレーター | `BRANCH_OUT` のパス | `{"results": [{"strategic_history", "attacks", "from", "turns"}]}`。metrics・invasion_events は無い |
| 人間の対局 | `battle_*.jsonl` | イベント1行1件。`TurnSnapshot(t, p)` は**プレイヤー p の手番 t の初め**。やり直しを含むので最終ランだけ使う（`scripts/convert_human_log.py`） |

`<map>_<実P1>-<実P2>` は盤上の先後。`--p1 V4 --p2 V200 --player-order both` なら `V4-V200`（V4先手）と `V200-V4`（V4後手）の両方ができる。`metadata.subject` が評価対象。

## 2. seed JSON の主な項目（`results[0]`）

| 項目 | 内容 |
|---|---|
| `result` | `P1_Win` / `P2_Win` / `P1_Win_MaxTurns` / `P2_Win_MaxTurns` / `Draw…`。`_MaxTurns` は上限での判定 |
| `turns` | 終局ラウンド |
| `strategic_history[]` | `{turn, properties[], units[], transport_squads[]}`。ラウンドごと1件 |
| `metrics[]` | `{turn, p1_props, p2_props, p1_units(資産額), p2_units, p1_funds, …, p?_obj{income_per_turn, owned_properties, zoc_area, npv, …}}`。`p?_units` は**個体数ではなく部隊の資産額** |
| `invasion_events[]` | `type` が `unit_produced`（unit_id, unit_type, x, y）、`unit_attacked`（attacker_id/…_unit_type/player_id, defender_id/…_unit_type, damage_value_dealt, counter_value_received）、`unit_loaded`、`unit_unloaded`（transport_id, cargo_id, unit_type, x, y）、`property_capture_progressed`。`turn` はラウンド番号、`player_id` は行動側 |
| `action_history[]` | `{round, turn, player_id, actions[]}`。`actions` は実行命令の Debug 文字列（`ProduceUnitCommand {…}`、`Wait {…}`、`Attack {…}`、`Drop {…}`） |
| `capital_route_history[]` | V4 の首都攻略DAG。`routes.routes[0].ground_units[]` に部隊ごとの `entity_id, unit_type, x, y, squad_mission, squad_target_x/y, execution_target_x/y, path[]`。`routes` が空の手番もある |
| `thinking_times` | `{"1": [ms…], "2": [ms…]}` 手番ごと |

`units[]` の個体: `unit_id, player_id, unit_type(日本語名), x, y, hp, cost, transporting_by, cargo_ids, …`。

## 3. 盤面の時点（最も間違えやすい）

- `strategic_history[turn==T]` は**ラウンド T で P1・P2 の両方が行動した後**の盤面。
  - 評価対象が後手なら「自軍手番の直後」、先手なら「自軍手番の後に敵が1手番動いた後」。先手の配置（前衛が砲の前にいたか等）をこの盤面で判定すると、敵の攻撃で消えた部隊を見落とす。
- **例外**: 決着したラウンドは手番の途中の盤面（`scripts/eval_matchup.py` の決着時処理）。P1 の行動中に決着すると P2 の `thinking_times` が `turns-1` 件になる。勝者が P1 とは限らない（反撃で P1 が全滅して P2 勝ちもある）。
- 終局後の時点は欠損として扱う。最終盤面を T40・T50 に持ち越さない。時点ごとに n（盤面がある局数）を併記する。n が違う行は、残った局の集合が違うので平均をそのまま比べない。
- 自軍手番の直後の盤面がどうしても要るときは、分岐シミュレーターを T1 から回して両手番の盤面を記録する（[analysis-recipes.md](analysis-recipes.md) の「手番途中の盤面」）。

## 4. 部隊・距離・兵種

- 積載中の部隊は `transporting_by` が非 null で、座標が `9999` になることがある。位置判定（前衛・射程・地域）からは外し、個体数には含める。
- `hp<=0` の個体が残る結果もある（古いスイープ）。数える前に件数を確認する。
- 撃破後に部隊番号が再利用されることがある。ID で追跡するときは、生産イベントと消失の手番で区切る。
- 距離は `engine/src/resources/grid.rs` と同じにする。hex は **odd-r オフセット**（`q = x - (y - (y&1))/2`、`r = y`、`max(|dq|, |dr|, |dq+dr|)`）。マンハッタン距離で代用しない。
- 兵種は `engine/src/resources/master_data/unit.csv`・`weapon.csv` から分類する（[../scripts/sweep_common.py](../scripts/sweep_common.py) の `UnitClasses`）。兵種名を決め打ちしない。
- 拠点数は `properties[].owner`。中立（`owner` が null）は数えない。`metrics.p?_props` と一致するか確かめる。

## 5. よくある誤読

- `開始残存＋生産−終了残存` は盤上から減った数で、純撃破数ではない（合流・輸送・ID再利用を含む）。
- 平均終局ターンは勝敗を問わず数える。負け局が早く終わると「速く勝った」ように見える（map_22 後手で実例）。勝ち・負け・判定を分けて書く。
- 「T40以内の勝ち」には首都占領も入る。全滅勝ちと分ける（`aggregate_sweep.py` の `end_type`）。
- 購入固定の結果を通常対戦の代わりにしない（[analysis-recipes.md](analysis-recipes.md) の「購入固定の落とし穴」）。
- 短縮ハッシュの違いは強さの差ではない。行動が同じかは全履歴で照合する。
