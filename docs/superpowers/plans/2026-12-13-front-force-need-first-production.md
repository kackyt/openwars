# 前線編成「必要数を先に決める」購入 実装計画

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 前線編成の購入順を「砲台 → 前衛の車両 → 軽歩兵」にし、要否を資金より先に判定する。資金の端数で変わるのは、軽歩兵の数だけにする。

**Architecture:** 新しいモジュール `front_force/need.rs` に、盤面から必要数と砲台の判断（Buy / Wait / GiveUp）を返す純粋関数を置く。`allocate_front_force` は、その結果を順に実行するだけにする。次のものは削除する。
- 交互購入（`pick_fillers`）
- 格上げ
- `wanted_gun`
- 貯金時に補充を止める動き

**Tech Stack:** Rust（engine クレート、V4 AI）、bevy_ecs、評価は Python スクリプト（`scripts/run_matchup_sweep.py`）

**Spec:** `docs/superpowers/specs/2026-12-13-front-force-need-first-production-design.md`

## Global Constraints

- 対象は `OPENWARS_V4_FRONT_FORCE=1` の経路だけ。フラグなしの挙動（従来ロジック）は1手も変えない。
- 新しい調整定数を足さない。使ってよい数値はユーザー決定の「幅＋1、最低3」と「4手番で回収」だけ。
- 兵種名・座標・マップ専用の決め打ちを足さない。
- `ground_lift` は残す（変更しない）。
- ソースには、ロジックが分かる日本語コメントを入れる。
- `cargo fmt --all -- --check`、`cargo clippy --all-targets --all-features -- -D warnings`、`cargo test` を通す。
- 評価は `--jobs 8`。seed は異なるものを各1局。同じ seed の反復はしない。

## Review Focus

1. **序盤（T1〜T3）で主戦場の近くに自軍がいない盤面**: 守りの判定は、主戦場へ砲台より先に着ける部隊と、この手番に買う予定の部隊を数える。T1 に砲台が Wait にならないこと（Task 3 のテスト `守りは到着見込みと今手番の購入で数える`）。
2. **砲台の候補マスが多すぎて GiveUp が一度も起きない**: 候補マスは主戦場の地点から `CAPITAL_ROUTE_REGION_RADIUS`（=3）以内に限る。既存の砲台の数（盤上＋積載中）以上の候補がなければ GiveUp（Task 2 のテスト）。
3. **輸送車を作れない盤面・砲台を作れない盤面**: GiveUp になり、前衛と軽歩兵の購入は続く（Task 4 のテスト）。
4. **前衛の車両を一度に多数買い、軽歩兵の資金がなくなる**: 前衛は不足分まで。砲台の予約分は使わない（Task 4 のテスト）。
5. **資金が少し違う盤面で、前衛・砲台の判断が変わる**: 判断の入力に資金を使わない。Task 2・3 の関数は資金を引数に取らない（シグネチャで保証）。

---

### Task 1: 進軍路の幅と前衛の必要数（＋実盤面での値の確認）

**Files:**
- Create: `engine/src/ai/v4/production_pipeline/front_force/need.rs`
- Modify: `engine/src/ai/v4/production_pipeline/front_force.rs`（`mod need;` の追加）
- Modify: `engine/src/ai/v4/capital_route/force_demand.rs:1261`（`frontage_width` を `pub(in crate::ai::v4)` に上げる。中身は変えない）
- Test: `engine/src/ai/v4/production_pipeline/front_force/tests.rs`

**Interfaces:**
- Produces:
  - `pub(super) fn screen_target(width: u32) -> u32` — 戻り値は `max(width + 1, 3)`。
  - `pub(super) fn route_width(scan: &BoardScan, anchor: GridPosition, enemies: &[UnitSnapshot], player: PlayerId, cache: &mut ActionTurnDistanceCache) -> u32`
    - `force_demand::frontage_width(map, anchor, enemies, turns)` を呼ぶ。
    - `turns` は、`scan.reference_capture_unit()` の諸元を使った `property_control::capture_arrival_turns` にする。
    - 占領部隊が無ければ 1 を返す。

- [ ] **Step 1: テストを書く**

```rust
#[test]
fn screen_target_is_route_width_plus_one_at_least_three() {
    assert_eq!(need::screen_target(1), 3);
    assert_eq!(need::screen_target(2), 3);
    assert_eq!(need::screen_target(3), 4);
    assert_eq!(need::screen_target(6), 7);
}
```

`route_width` のテストも書く。`row_map` で幅1の通路（両側が海）を作り、その先の敵に対して `route_width(..) == 1` になることを確かめる。

- [ ] **Step 2: 失敗を確認** — `cargo test -p engine screen_target_is_route_width` が、未定義のエラーで FAIL する。
- [ ] **Step 3: `need.rs` に2関数を実装し、`frontage_width` の可視性を上げる**
- [ ] **Step 4: テストが通ることを確認** — `cargo test -p engine front_force` が PASS する。
- [ ] **Step 5: 診断出力に幅を足す** — `FRONT-FORCE` の JSON（front_force.rs:896 付近）に `"route_width"` と `"screen_target"` を足す。
- [ ] **Step 6: 実盤面の値を測る（ユーザー確認の CP）**

```bash
cargo build --release -p mcp-server && cp target/release/mcp-server.exe .tmp/need-first/t1.exe
OPENWARS_FRONT_FORCE_DIAG=1 を付けて、次の条件で `scripts/run_matchup_sweep.py` を実行する:
  map_17,map_20 / seed 1 / both / max-turns 15
  --env 変種:OPENWARS_V4_FRONT_FORCE=1 --env 変種:OPENWARS_FERRY_FOOT_PLAN=1 --env 変種:OPENWARS_GUN_TURN_DIAG=1（stderr を残すため）
```

期待する結果: `logs/servers/*.stderr.log` の `FRONT-FORCE` 行から、手番ごとの `anchor` / `route_width` / `screen_target` を抜き出し、ユーザーに見せる。ユーザーの「進軍路の幅」の感覚と合わなければ、ここで止める。

- [ ] **Step 7: コミット** — `feat: 前線編成の前衛必要数（進軍路の幅+1、最低3）を算出`

### Task 2: 砲台の判断（置き場所と4手番回収）

**Files:**
- Modify: `engine/src/ai/v4/production_pipeline/front_force/need.rs`
- Test: `engine/src/ai/v4/production_pipeline/front_force/tests.rs`

**Interfaces:**
- Produces:
  - `pub(super) enum GunDecision { Buy, Wait(GunWait), GiveUp }`
  - `pub(super) enum GunWait { ThinScreen, NoPayback }`
  - `pub(super) fn gun_sites(map: &Map, anchor: GridPosition, gun: &UnitStats, enemies: &[UnitSnapshot], occupied: &HashSet<GridPosition>, chart: &DamageChart) -> Vec<(GridPosition, i64)>`
    - 置き場所の候補と、各マスの「最良の1射の価値」を返す。
    - 1射の価値は、artillery_ferry の `shot_value` と同じ式（基本ダメージ×敵の価格×敵HP÷10000）を UnitSnapshot 版で計算する。
  - `pub(super) fn gun_decision(sites: &[(GridPosition, i64)], guns_owned: usize, gun_cost: u32, carrier_cost: u32, screen_ready: bool) -> GunDecision`

`gun_sites` の条件（すべて満たすマス）:
- 主戦場の地点から距離 `CAPITAL_ROUTE_REGION_RADIUS` 以内である。
- 占有されていない。
- 砲台が置ける地形である（砲台の移動種別で進入コストが 99 未満）。
- 射程内に、損害を与えられる敵がいる。
- 1手番で撃破されない。射程（移動力＋射程）内の敵の直接攻撃の基本ダメージの和が 100 未満。

`gun_decision` の判定順（spec 5.1 と 6.5）:
1. `!screen_ready` なら `Wait(ThinScreen)`。
2. `sites.len() <= guns_owned` なら `GiveUp`。
3. 最良の1射の価値×4 < `gun_cost + carrier_cost` なら `Wait(NoPayback)`。
4. それ以外は `Buy`。

- [ ] **Step 1: テストを書く**（`flat_map` を使う）
  - `gun_decision`: 守りが薄ければ、ほかの条件によらず `Wait(ThinScreen)`。
  - 候補2マス・既存砲台2台なら `GiveUp`。
  - 1射の価値 5_000 ×4 < 23_500 なら `Wait(NoPayback)`。
  - 1射の価値 6_000 ×4 ≥ 23_500 なら `Buy`。
  - `gun_sites`: 射程内に損害を与えられる敵がいないマスは含まない。主戦場から4マス以上離れたマスも含まない。
- [ ] **Step 2: 失敗を確認** — `cargo test -p engine gun_decision` が FAIL する。
- [ ] **Step 3: 実装**
- [ ] **Step 4: テストが通ることを確認** — `cargo test -p engine front_force` が PASS する。
- [ ] **Step 5: コミット** — `feat: 前線編成の砲台判断（置き場所・4手番回収・守り）`

### Task 3: 守りの数え方と前衛の車両の不足

**Files:**
- Modify: `engine/src/ai/v4/production_pipeline/front_force/need.rs`
- Test: `engine/src/ai/v4/production_pipeline/front_force/tests.rs`

**Interfaces:**
- Consumes: `screen_target`（Task 1）
- Produces:
  - `pub(super) fn screen_count(units: &[(UnitStats, Option<u32>)], deadline: u32, include_capturers: bool) -> u32`
    - `units` は、部隊ごとに（諸元, 主戦場への到着手番）を持つ。
    - 直接戦闘の地上部隊で、到着手番が `deadline` 以下のものを数える。
    - `include_capturers=false` のときは、占領できる部隊を除く（車両の不足の判定用）。
  - `pub(super) fn screen_unit_type(available: &[(UnitType, UnitStats)], chart: &DamageChart, enemies: &[UnitSnapshot], arrival: &HashMap<UnitType, u32>) -> Option<(UnitType, UnitStats)>`
    - 条件は `pick_core_direct` の前半と同じ。直接戦闘、占領できない、敵に損害を与えられる、到着できる。
    - 選ぶのは最も安い兵種。同じ価格なら `mean_damage_from` が小さい方、次に兵種名の順。

呼び出し側（Task 4）が渡す値:
- 守りの判定の `deadline`: 輸送車の、施設から主戦場への到着手番＋1。今の `prepare_screen` の deadline と同じ。
- 車両の不足の判定の `deadline`: 上限なし（`u32::MAX`）。到着できる車両はすべて数える。
- `units`: 盤上の自軍部隊。他の作戦に割り当て済みの部隊は除く（`committed_combat_assignments` の objective が主戦場の地点から `CAPITAL_ROUTE_REGION_RADIUS` より遠いもの）。これに、この手番にすでに積んだ購入（`state.commands`、到着手番は施設から計算）を加える。

- [ ] **Step 1: テストを書く**
  - `守りは到着見込みと今手番の購入で数える`: 盤上は0体で、今手番の購入として軽歩兵3体（到着2手番）、deadline=3、`include_capturers=true` のとき 3。
  - 同じ入力で `include_capturers=false` なら 0。
  - 到着手番が deadline を超える部隊、到着できない（None）部隊は数えない。
  - `screen_unit_type`: 装甲車 4_200 と中戦車 18_000 が両方到着できるなら、装甲車を選ぶ。安い方が到着できなければ、中戦車を選ぶ。
- [ ] **Step 2: 失敗を確認** — `cargo test -p engine screen_count` が FAIL する。
- [ ] **Step 3: 実装**
- [ ] **Step 4: テストが通ることを確認**
- [ ] **Step 5: コミット** — `feat: 前線編成の守りの数え方と前衛車両の選択`

### Task 4: 購入の流れを置き換える

**Files:**
- Modify: `engine/src/ai/v4/production_pipeline/front_force.rs:674-905`（`allocate_front_force` の Standard 分岐）、モジュール冒頭のコメント（:1-33）
- Remove: `pick_fillers`、`pick_core_direct`（`screen_unit_type` に置き換え）、`fill_facility_count`、格上げの処理、`wanted_gun`。`saves_for_gun` は残して再利用する。
- Test: `engine/src/ai/v4/production_pipeline/front_force/tests.rs`（削除した関数のテストは削除または置き換え）

**Interfaces:**
- Consumes: Task 1〜3 のすべて

新しい Standard 分岐の手順（機動編成への分岐 `allocate_mobile_force` は今のまま）:
1. `enemies`、`anchor`、`width = route_width(..)`、`target = screen_target(width)` を求める。
2. **守り**: `screen_count(.., deadline=輸送車の到着+1, include_capturers=true) >= target` を `screen_ready` とする。
3. **砲台**: `gun_decision(gun_sites(..), guns_owned, gun.cost, carrier.cost, screen_ready)` で判定する。
   - Buy で資金が足りれば、砲台を `buy` する。輸送車の分の予約（`carrier_reserve`）と施設の確保は今の `has_spare_facility` の扱いを維持する。
   - Buy で資金が足りず、`saves_for_gun(true, has_units_after_turn, remaining, income, gun.cost + carrier_reserve)` なら、`gun.cost + carrier_reserve` を予約額として残す（以降の購入で使わない）。
4. **前衛の車両**: `deficit = target.saturating_sub(screen_count(.., u32::MAX, false))`。`screen_unit_type` の兵種を、予約額を除いた資金と空き施設の範囲で、最大 `deficit` 両買う。
5. **端数**: 最も安い占領部隊（`scan.reference_capture_unit()` と同じ選び方）を、予約額を除いた資金と空き施設（輸送車の分を残す）がある限り買う。
6. `GunTeams` の派遣（`prepare_screen` の派遣部分と `team.staging` / `team.missing` の更新）は、砲台を買った手番だけ今のとおり行う。`prepare_screen` の購入部分は、手順4に置き換わるので使わない。
7. 診断 `FRONT-FORCE` に `gun_decision`、`screen_ready`、`deficit`、`reserved` を足す。

- [ ] **Step 1: テストを書く**（`multi_factory_scan` を使う。既存の `gun_and_screen_are_planned_together_before_transport` を参考にする）
  - `資金が10G違っても砲台と前衛の購入は同じ`: funds=N と N+10 で `allocate_front_force` を実行し、軽歩兵以外の購入の多重集合が一致する。
  - `砲台を貯める手番も軽歩兵は買う`: Buy だが資金不足の盤面で、砲台の予約額を残したうえで軽歩兵を買う。
  - `輸送車を作れない盤面では砲台を諦めて前衛と軽歩兵を買う`
  - `前衛の車両は不足分までしか買わない`: target=3、既存の車両2両なら1両だけ買う。
- [ ] **Step 2: 失敗を確認**
- [ ] **Step 3: 実装し、不要になった関数とそのテストを削除する**
- [ ] **Step 4: 全体の検証**

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
```

期待する結果: すべて成功する。フラグなしの経路の既存テストも、変更なしで通る。

- [ ] **Step 5: フラグなしの挙動が変わらないことを確認**

`main-comparison-20261212` と同じ条件で、フラグなしの変種を map_20・map_17 の seed1 両順で回す。変更前のバイナリ（`.tmp/perf-pass2/opt2.exe`）と、`scripts/compare_action_histories.py` で行動履歴を比べ、完全一致することを確かめる。

- [ ] **Step 6: コミット** — `feat: 前線編成の購入を必要数先行（砲台→前衛→軽歩兵）に置き換え`

### Task 5: 検証（Gate 1・Gate 2）— ユーザー確認の CP

**Files:** なし（`.tmp/need-first/` に結果を置く）

- [ ] **Step 1: バイナリを固定する** — `cp target/release/mcp-server.exe .tmp/need-first/after.exe`。変更前は `.tmp/perf-pass2/opt2.exe`（`934ac9c`、前線編成の挙動は 3549c59 と同じ）を使う。SHA256 を控える。
- [ ] **Step 2: Gate 1（資金感度）** — `.tmp/budget3549/` と同じ方法（隔離コピー＋`plan_production_with_registry` の影実行）で after を計測し、`subst.py` で集計する。変更前は ±100G で1.8%、±500G で9.9%。これより明確に下がることを確認する。
- [ ] **Step 3: Gate 2（適用8マップ）**

```bash
python -X utf8 scripts/run_matchup_sweep.py --variant before=.tmp/perf-pass2/opt2.exe --variant after=.tmp/need-first/after.exe \
  --env before:OPENWARS_V4_FRONT_FORCE=1 --env before:OPENWARS_FERRY_FOOT_PLAN=1 \
  --env after:OPENWARS_V4_FRONT_FORCE=1 --env after:OPENWARS_FERRY_FOOT_PLAN=1 \
  --map map_17,map_20,map_22,map_25,map_35,map_39,map_44,map_47 --seeds 1,2,3,4 \
  --p1 V4 --p2 V200 --player-order both --games 1 --repeats 1 --max-turns 50 --grid-type hex --jobs 8 \
  --out-dir .tmp/need-first/gate2
```

集計には次を使う。
- `.claude/skills/openwars-battle-analyzer/scripts/aggregate_sweep.py`（`--expected-games 64`）
- `production_timeline.py`
- `gun_screen_audit.py`
- `.tmp/composition-analysis/gun_value.py`

- [ ] **Step 4: 合格判定と報告**

spec 6 の目安で判定し、ユーザーに報告する。
- map_20 が同等以上
- map_17 後攻の決着が早まる
- 序盤の砲台の購入手番が遅れない
- そのほかのマップが大きく悪化しない

map_20 が悪化した場合は、ここで止める。固定バイナリの再生と診断トレースの方針を提案する。
