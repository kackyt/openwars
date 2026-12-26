# 戦略（#33 の PR 3）Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** V4 が立てている数手番先までの方針（勝ち筋、取る拠点、守る拠点、生産の計画、前の手番からの変化）を、拠点ごとの一覧にして WASM と MCP から返す。

**Architecture:** 作戦と部隊の目標は、控えの盤面に残っている V4 の計画をそのまま読む。購入の見込みは、控えの盤面と V4 の状態をすべて写した「使い捨ての盤面」（`TrialBoard`）で V4 の生産の段だけを進めて求め、終わったら捨てる。写し元は `&World` で受け取るので、控えの盤面とその後の V4 の手は変わらない。

**Tech Stack:** Rust 2024、bevy_ecs 0.15.4、serde / serde_json。

**Spec:** `docs/superpowers/specs/2026-12-25-llm-advisor-design.md`（6.9、10.3）

## 先に測った結果

2026-12-26 に、V4 同士（ヘックス、種 1、8 ターン）の 9 マップ（map_1・2・3・5・6・20・29・37・42）で、試作した `TrialBoard` の見込みと P1 の実際の購入（304 件）を比べた。

| 求めた時点と方法 | 兵種まで当たった購入 | 施設まで当たった購入 |
|---|---|---|
| 手番の初め、今の盤面のまま | 114（38%） | 79（26%） |
| 手番の初め、施設の上の未行動の部隊がどくものとする | 275（90%） | 238（78%） |
| 部隊が動き終わった後 | 72 手番のすべてで、順序まで一致 | 同左 |

- V4 の生産は、部隊が乗っている施設を使えないものと数える。手番の初めは、前の手番に作った部隊が工場に残っているので、今の盤面のままでは見込みがほとんど出ない。
- 盤面の複製は 0.2 ms、購入の計算は最大 25 ms（map_6、release）。

## 決めたこと

1. **購入の見込みは、施設の上の未行動の部隊が近くへどくものとして求める。** 部隊が残っている間は「見込み」、動き終わっていれば「実際に選ぶ購入」と区別し、前提を出力に入れる。
2. **一覧は「この手番の目標」に絞る。** 標準マップの首都の作戦は、目標の拠点を 40 か所以上ためている。`captures` には島ごとの作戦と分隊がこの手番に狙う拠点と敵の首都だけを入れ、残りは作戦の `later_targets`（座標だけ）にする。
3. **陣地線は、V4 が実際に使う線（`capture_completion::line_cells` と `line_need`）から出す。** 設計書が挙げた `hold_line_diagnostics_for_player` は診断専用で、V4 の判断には使われていない。
4. **前の手番からの変化は、計画を立て直す直前の作戦の一覧と比べて求める。** 作戦の番号は島ごとに使い回されるので、`created_turn` だけでは、いったん止まって再開した作戦を見分けられない。
5. **作戦を進められない理由は、英文の文字列から列挙型にする。** 英文は診断ログのために `Display` で残し、日本語の説明を別に付ける。
6. **勝利予定の手番は出さない。** 首都の攻略の完了予定も同じ値なので、出さない。

## Global Constraints

- V1〜V4、V100、V200 の行動を変えない。足すのは `Clone`、読み取りの関数、助言からだけ呼ぶ関数、診断の記録の項目だけにする。
- `World` を受け取る助言の関数は、控えの盤面を `&World` で受け取る。書き込むのは `TrialBoard` の中だけにする。
- V4 の計画にない拠点を「V4 が狙っている」と読める形で返さない。
- 記録がない項目は、空でなく「計画なし」と返す。
- 手番数は「今の見込み」として返す。勝利予定の手番は返さない。
- 場所に関わる情報には座標を、部隊には ID を付ける。部隊の ID は 10 進の文字列にする。
- ソースコードに日本語のコメントを入れる。
- 各タスクの終わりに `cargo fmt --all -- --check`、`cargo clippy --all-targets --all-features -- -D warnings`、`cargo test -p engine --test ai_determinism --test ai_decision_contracts` を通す。
- コミットメッセージの末尾に `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>` を付ける。

## Review Focus

1. **一部の施設で自分で買った後に戦略を聞く** → 使った施設と資金を除いた見込みが返り、前の計画の不足や予定が混ざらない。Task 2 で確かめる。
2. **施設を敵が占領中、または動けない部隊が施設をふさいでいる** → その施設での購入を返さない。Task 2 で確かめる。
3. **聞かれなかった手番の次に聞く** → 変化は「前の手番の計画なし」と返り、2 手番前の計画と比べない。Task 4 で確かめる。
4. **占領の途中で、占領値が減っている拠点** → 残りの占領値で手番数が出る。Task 1 で確かめる。
5. **決着した盤面、拠点が 1 つもない盤面** → 決着後は `game_over`、拠点がなければ panic せず「計画なし」。Task 5 で確かめる。

## File Structure

| ファイル | 役割 |
|---|---|
| `engine/src/ai/plan_copy.rs`（新規） | V4 が持つ状態を別の World へ写す |
| `engine/src/advisor/trial.rs`（新規） | 使い捨ての盤面。部品の複製、施設を空ける、生産だけを進める |
| `engine/src/advisor/strategy/mod.rs`（新規） | `Strategy` の型と組み立て、「計画なし」の表し方 |
| `engine/src/advisor/strategy/operations.rs`（新規） | 勝ち筋、作戦の一覧、前の手番からの変化 |
| `engine/src/advisor/strategy/targets.rs`（新規） | 取る拠点、守る拠点、陣地線 |
| `engine/src/advisor/strategy/purchases.rs`（新規） | 生産の計画 |
| `engine/src/ai/v4/property_control.rs` | 占領完了までの手番数を、両軍について求める |
| `engine/src/ai/v4/victory_roadmap.rs` ほか | 進められない理由の列挙型、目的と段階の日本語 |
| `engine/src/advisor/{mod,proposal,json,reason}.rs`、`engine/src/wasm.rs`、`mcp-server/src/main.rs` | 問い合わせの口 |
| `engine/tests/advisor_strategy.rs`（新規） | 実際の対局での検証 |

---

### Task 1: 両軍の占領完了までの手番数

**Files:**
- Modify: `engine/src/ai/v4/property_control.rs`（`capture_threats`）、`engine/src/advisor/analysis.rs`
- Test: `property_control.rs` の `tests`

**Interfaces:**
- Produces:
  ```rust
  /// 拠点と、いちばん早く占領を終える部隊。`CaptureThreat` を置き換える
  pub(crate) struct CaptureForecast { pub property: GridPosition, pub unit: Entity, pub turns: u32 }
  /// 占領する側。手番の軍は今の手番を 1、相手は次の相手の手番を 1 と数える
  pub(crate) enum Capturers { Active(PlayerId), EnemiesOf(PlayerId) }
  pub(crate) fn capture_forecasts(world: &World, by: Capturers, wanted: impl Fn(GridPosition, &Property) -> bool, within_turns: u32) -> Vec<CaptureForecast>;
  pub(crate) fn capture_threats(world: &World, owner: PlayerId, within_turns: u32) -> Vec<CaptureForecast>; // 上の関数を呼ぶ
  ```

決まり:
- 手番の軍の行動済みの部隊は、次の自分の手番から動けるものとして 1 を足す。移動だけ済んだ部隊は、今いる拠点の占領だけは今の手番にできる。相手の部隊の行動済みの印は見ない。
- 部隊は、直線距離から求めた手番数の下限が小さい順に調べ、下限が今の最良より大きくなったら打ち切る。答えは打ち切らないときと同じにする（同点は位置の行・列の順）。

- [ ] **Step 1: 失敗するテストを書く**
  ```rust
  // 平地 12x12。占領値 200 の都市。歩兵の移動力 3、HP 100（1 回に 100 減らす）
  #[test] fn a_unit_on_the_property_finishes_on_its_second_action() { /* 自軍 2、敵 2 */ }
  #[test] fn a_unit_that_already_acted_needs_one_more_turn() { /* 自軍だけ 3 */ }
  #[test] fn moving_turns_and_remaining_points_are_counted() { /* 距離 6、占領値 100 → 2（移動 2 手番目に占領を始めて終わる） */ }
  #[test] fn a_damaged_unit_captures_more_slowly() { /* HP 45（1 回に 50）、占領値 200、拠点の上 → 4 */ }
  #[test] fn unreachable_and_loaded_units_are_ignored() { /* 海の向こう、搭載中 → 空 */ }
  #[test] fn pruning_keeps_the_same_answer() { /* map_6 を 5 ターン進めた盤面で、打ち切りなしの総当たりと一致 */ }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --lib property_control`。期待: コンパイルエラー
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — 同じコマンドと `cargo test -p engine --test advisor_analysis` が成功
- [ ] **Step 5: コミット** — `feat(advisor): 両軍の占領完了までの手番数を求める (Refs #33)`

---

### Task 2: 使い捨ての盤面と購入の見込み

**Files:**
- Create: `engine/src/ai/plan_copy.rs`、`engine/src/advisor/trial.rs`
- Modify: V4 の状態の型（`Clone` を足す）、`engine/src/ai/mod.rs`、`engine/src/ai/v4/mod.rs`（`copy_state`、`reset_turn_plan`）、`engine/src/ai/runtime/turn.rs`（`execute_production_step`）、`engine/src/ai/v4/trace.rs`（`forget`）
- Test: `trial.rs` の `tests`

**Interfaces:**
- Produces:
  ```rust
  // ai/plan_copy.rs
  pub(crate) fn copy_ai_state(from: &World, to: &mut World);      // 下で crate::ai::v4::copy_state を呼ぶ
  // ai/runtime/turn.rs — 部隊を動かさずに生産の段だけを進める
  pub(crate) fn execute_production_step(world: &mut World, player_id: PlayerId) -> Option<String>;
  // ai/v4/trace.rs
  impl ProductionTraceDiagnostics { pub(crate) fn forget(&mut self, player_id: PlayerId); }
  // advisor/trial.rs
  pub(super) struct TrialBoard { .. }
  impl TrialBoard {
      pub(super) fn copy_of(board: &World) -> Self;
      pub(super) fn world(&self) -> &World;
      /// この手番にこれから買う部隊。`next` は V4 の今の提案
      pub(super) fn purchases(&mut self, player: PlayerId, next: &ProposedMove) -> (PurchaseBasis, Vec<ProposedMove>);
  }
  ```

決まり:
- 部隊と拠点は、同じ `Entity` の番号で作る（V4 の計画は番号で覚えているため）。イベントは写さない。
- **部品の組（archetype）も、控えの盤面と同じ順に作る。** V4 の生産には部隊を調べる順番で結果が変わる所があり、`bevy_ecs` の順番は組が作られた順で決まる。部品を 1 つずつ付けた最初の実装では、全 56 マップの 560 手番のうち 4 手番で購入がずれた。
- 部隊が動き終わった後は、生産の段だけでなく V4 の手番をそのまま進める。対局の乱数の種は写さない。
- 施設を空けるのは、未行動・未移動の自軍部隊だけ。`reachable_tiles_for` のうち、部隊も自軍の生産施設もない、いちばん近いマス（同じなら行・列の順）へ移す。なければ動かさない。
- `buy_until_done` は、盤面が受け付けて資金が減った購入だけを、買った順に返す。
- `reset_turn_plan` は、その手番の生産の記録も捨てる（立て直す前の計画の不足や予定を混ぜないため）。

- [ ] **Step 1: 失敗するテストを書く**
  ```rust
  #[test] fn every_resource_is_copied() {
      // map_1・3・5・6・29・37 を V4 同士で 6 ターン。毎手番の初めに写し、控えにある Resource の名前の集合が
      // Events<…>・Schedules・WaitProbe を除いて一致する
  }
  #[test] fn units_and_properties_keep_their_ids() { /* BoardSnapshot が一致する */ }
  #[test] fn purchases_match_what_v4_buys_after_the_last_move() {
      // map_1・3・6・5・29・37 を提案どおりに 6 ターン。部隊が動き終わった最初の提案の時点の見込みと、
      // その手番に実際に実行された購入が、順序まで一致する
  }
  #[test] fn units_on_factories_make_room() { /* 工場の上の未行動の歩兵 → どいて、その工場の購入が返る */ }
  #[test] fn blocked_or_used_factories_are_not_offered() { /* 行動済みの部隊、敵の歩兵が乗る工場 → その施設の購入がない */ }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --lib advisor::trial`。期待: コンパイルエラー
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — 同じコマンドと `cargo test -p engine --test advisor_proposal --test advisor_detail` が成功
- [ ] **Step 5: コミット** — `feat(advisor): V4 の計画を写した使い捨ての盤面で購入の見込みを求める (Refs #33)`

---

### Task 3: 進められない理由の列挙型と、日本語の名前

**Files:**
- Modify: `engine/src/ai/v4/victory_roadmap.rs`、`victory_roadmap/{dependency_graph,execution_observation,tests}.rs`、`engine/src/ai/v4/operation.rs`、`engine/src/ai/production/demand.rs`、`engine/src/ai/island_campaign.rs`、`engine/src/advisor/reason.rs`、`mcp-server/src/invasion_trace.rs`
- Test: `victory_roadmap.rs` の `tests`

**Interfaces:**
- Produces:
  ```rust
  pub enum BlockedReason {
      NoCapitalSchedule, CapitalPlanForming, EnemiesRemain { count: usize },
      NoCapturer, UnreachableObjective, NoTransport(String), StepFailed(String), LeftIsland(String), MissingData(&'static str),
  }
  impl Display for BlockedReason;                       // 今までの英文と同じ
  impl BlockedReason { pub fn description(&self) -> String; }
  // StrategicOperation.blocked_reason: Option<BlockedReason>（OperationStepRecord は String のまま）
  impl StrategicPurpose { pub fn description(self) -> &'static str; }   // 島の占領 / 島の防衛 / 首都の攻略
  impl OperationPhase { pub fn description(self) -> &'static str; }     // 編成中 / 乗船中 / 輸送中 / 揚陸中 / 敵を排除中 / 占領中 / 保持中 / 完了 / 停止中
  impl VictoryRoute { pub fn description(self) -> &'static str; }       // 敵の首都の占領 / 敵の全滅
  impl OperationKind { pub fn description(self) -> &'static str; }      // 防衛 / 占領 / 首都の攻略
  impl IslandCampaignDecision { pub fn description(self) -> &'static str; } // 監視 / 拡張 / 確保 / 防衛 / 争奪 / 増援 / 撤退 / 強襲
  impl UnfilledReason { pub fn description(self) -> &'static str; }
  ```

- [ ] **Step 1: 失敗するテストを書く** — `blocked_reasons_keep_the_logged_text`: 英文が今までと同じ（`"no executable capital assault schedule has been selected"`、`"3 local enemies remain but no executable suppression forecast exists"`、`"capital combat plan is forming but has no executable suppression turn"`）。どの説明にも英字が残らない
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --lib victory_roadmap`。期待: コンパイルエラー
- [ ] **Step 3: 実装する** — `local_node_state` の文字列の比較は `BlockedReason::NoCapitalSchedule` との比較にする。`reason.rs` の `match` は `description()` に置き換える
- [ ] **Step 4: 通ることを確かめる** — 同じコマンドと `cargo test -p mcp-server`、`cargo test -p engine --test advisor_proposal` が成功
- [ ] **Step 5: コミット** — `refactor(ai/v4): 作戦を進められない理由を列挙型にし、日本語の説明を付ける (Refs #33)`

---

### Task 4: 勝ち筋、作戦、前の手番からの変化

**Files:**
- Create: `engine/src/advisor/strategy/mod.rs`、`engine/src/advisor/strategy/operations.rs`
- Modify: `engine/src/advisor/proposal.rs`（`Planner`）、`engine/src/advisor/mod.rs`
- Test: `operations.rs` の `tests`、`engine/tests/advisor_strategy.rs`

**Interfaces:**
- Produces:
  ```rust
  // strategy/mod.rs — JSON は {"status": "planned", "value": …} か {"status": "none", "note": "計画なし"}
  #[serde(tag = "status", rename_all = "snake_case")]
  pub enum Planned<T> { Planned { value: T }, None { note: &'static str } }
  pub struct Strategy {
      pub victory: Planned<VictoryPlan>, pub operations: Planned<Vec<OperationView>>,
      pub captures: Planned<Vec<CaptureTarget>>, pub other_captures: Vec<CaptureTarget>,
      pub defenses: Planned<Vec<DefenseTarget>>, pub other_threats: Vec<DefenseTarget>,
      pub hold_line: Planned<HoldLineView>, pub production: Planned<ProductionPlan>,
      pub changes: Planned<PlanChanges>, pub assumptions: Vec<&'static str>,
  }
  // strategy/operations.rs
  pub struct VictoryPlan { pub route: &'static str, pub capital: Option<Cell>, pub stage: Option<&'static str>, pub blocked: Option<String> }
  pub struct OperationView {
      pub id: u64, pub purpose: &'static str, pub anchor: Cell, pub stage: &'static str,
      pub decision: Option<&'static str>, pub reason: Option<String>,     // 島ごとの判断と、その理由（V4 の記録）
      pub continued: bool, pub turns_to_complete: Option<u32>,            // 首都の攻略は None
      pub blocked: Option<String>, pub assigned: AssignedForce, pub shortfall: Option<Shortfall>,
      pub later_targets: Vec<Cell>,                                       // Task 5 で入れる
  }
  pub struct AssignedForce { pub transports: usize, pub capturers: usize, pub combat: usize }
  pub struct Shortfall { pub transport: Option<UnitTypeKey>, pub transport_slots: u32, pub capturers: u32, pub ground_combat: u32, pub combat: u32, pub budget: u32 }
  pub struct PlanChanges { pub added: Vec<OperationRef>, pub finished: Vec<OperationRef>, pub dropped: Vec<OperationRef>, pub retargeted: Vec<Retargeted> }
  pub struct OperationRef { pub id: u64, pub purpose: &'static str, pub anchor: Cell }
  pub struct Retargeted { pub id: u64, pub purpose: &'static str, pub from: Cell, pub to: Cell }
  // proposal.rs
  pub(super) struct KnownOperation { pub id: StrategicOperationId, pub purpose: StrategicPurpose, pub anchor: GridPosition, pub objectives: Vec<GridPosition> }
  impl Planner { pub(super) fn previous_operations(&self, player: PlayerId) -> Option<&[KnownOperation]>; }
  ```

決まり:
- `Planner::think` は、手番が変わったら、計画を立て直す前に、有効な作戦の一覧を控える。直前の自分の手番に計画していなければ `None`。
- 変化は（番号、目的）の組で比べる。前にあって今ない作戦は、目標の拠点がすべて自軍のものなら「終わった」、そうでなければ「やめた」。目的が変わった作戦は、前の目的をやめて（終えて）新しい目的が加わったものとする。
- 段階と進めない理由は、敵の首都を目標に含む有効な作戦のもの。

- [ ] **Step 1: 失敗するテストを書く**
  ```rust
  // operations.rs
  #[test] fn changes_tell_added_finished_dropped_and_retargeted_apart() { /* 作戦 5 つの前後を直接渡す */ }
  #[test] fn a_changed_purpose_is_a_new_operation() { /* 占領 → 防衛 */ }
  // tests/advisor_strategy.rs
  #[test] fn changes_need_a_plan_in_the_previous_turn() {
      // map_3。3・4 ターン目に聞く → planned。5 ターン目は聞かず 6 ターン目に聞く → {"status":"none","note":"前の手番の計画なし"}
  }
  #[test] fn the_expected_victory_turn_is_not_shown() { /* 首都の攻略の turns_to_complete が None、JSON に victory_turn がない */ }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --lib advisor::strategy`。期待: コンパイルエラー
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる**
- [ ] **Step 5: コミット** — `feat(advisor): 勝ち筋・作戦・前の手番からの変化を返す (Refs #33)`

---

### Task 5: 取る拠点と守る拠点

**Files:**
- Create: `engine/src/advisor/strategy/targets.rs`
- Modify: `engine/src/ai/v4/trace.rs` と `production_pipeline/mod.rs`（`ProductionOperationTrace.objectives`）、`engine/src/ai/v4/home_defense.rs`（`assignments`）、`engine/src/ai/v4/capture_completion.rs`（`hold_line`）
- Test: `engine/tests/advisor_strategy.rs`

**Interfaces:**
- Produces:
  ```rust
  pub struct CaptureTarget {
      pub at: Cell, pub terrain: &'static str, pub owner: Option<u32>, pub operation: Option<u64>,
      pub reasons: Vec<&'static str>, pub income: u32, pub units: Vec<AssignedUnit>,
      pub own: Option<CaptureTime>, pub enemy: Option<CaptureTime>,
  }
  pub struct DefenseTarget { pub at: Cell, pub terrain: &'static str, pub operation: Option<u64>, pub units: Vec<AssignedUnit>, pub enemy: Option<CaptureTime>, pub income: u32, pub production_site: bool }
  pub struct CaptureTime { pub turns: u32, pub unit: UnitKey }
  pub struct AssignedUnit { pub unit: UnitKey, pub unit_type: UnitTypeKey, pub at: Cell, pub role: &'static str } // 占領 / 輸送 / 戦闘
  pub struct HoldLineView { pub cells: Vec<Cell>, pub needed: Vec<Cell> }   // needed: 空けると次の敵の手番に入られるマス
  // home_defense.rs
  pub(crate) fn assignments(world: &World, player: PlayerId) -> Vec<(GridPosition, Entity)>;   // この手番の計画だけ
  // capture_completion.rs
  pub(crate) fn hold_line(world: &World, player: PlayerId) -> Option<(Vec<GridPosition>, Vec<GridPosition>)>;  // 小規模マップだけ
  ```

取る拠点（自軍のものでない拠点だけ）の順: 島ごとの防衛・攻勢の作戦の目標（V4 の優先順）→ 分隊だけが向かっている拠点（自軍が早く終える順）→ 敵の首都。
`later_targets` は、有効な作戦の目標のうち `captures` にない未所有の拠点。
`other_captures` は、計画のどこにもなく、自軍が 5 手番以内に、敵より遅くならずに取れる拠点。早い順。
狙う理由は、ルールから言えることだけ: 「占領すると勝ちになります」（敵の首都）、「部隊を作れるようになります」（自軍の首都から生産できる距離の生産施設）、「敵の生産を止めます」、「収入が増えます」、「敵の収入が減ります」。

守る拠点（自軍の拠点だけ）: 本拠防衛の割り当て、防衛の分隊の目標、生産の計画の防衛の作戦の目標、島の防衛の作戦。島の防衛は、その島で敵が 10 手番以内に占領を終えられる自軍の拠点とし、1 つもなければ代表の地点にいちばん近い自軍の拠点とする。敵の手番数の早い順。
`other_threats` は、計画になく、敵が 5 手番以内に占領を終えられる拠点。
手番数の上限は 10。超えるか、部隊が自力で着けなければ `None`。

- [ ] **Step 1: 失敗するテストを書く**
  ```rust
  fn check(game: &mut GameSession) -> Strategy;  // 毎回、次を確かめる
  // 取る拠点: 盤面の所有者・種類と一致し、自軍のものでない。守る拠点: 自軍のもの
  // captures・other_captures・later_targets は重ならない。defenses と other_threats も重ならない
  // 担当の部隊は盤上の自軍で、位置と兵種が一致する。operation は operations にある番号
  #[test] fn every_kind_of_map_has_a_strategy() {
      // map_6（標準）・map_1（小規模）・map_3（島）を提案どおりに 8 ターン。毎手番の初めと終わりに check
      // 3 つとも victory・captures・production が planned になる手番がある。defenses も map ごとに 1 回以上
      // hold_line は map_1 だけ planned
  }
  #[test] fn turns_to_capture_are_right_on_a_small_board() {
      // 組み立てた盤面: 自軍の歩兵が中立都市から 1 手番、敵の歩兵が自軍都市の上 → own.turns 2、enemy.turns 2
  }
  #[test] fn a_board_without_properties_has_no_plan() { /* panic せず、captures と defenses が none */ }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --test advisor_strategy`。期待: コンパイルエラー
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる**
- [ ] **Step 5: コミット** — `feat(advisor): 取る拠点と守る拠点を、担当の部隊と手番数つきで返す (Refs #33)`

---

### Task 6: 生産の計画

**Files:**
- Create: `engine/src/advisor/strategy/purchases.rs`
- Modify: `engine/src/advisor/reason.rs`（`production_of` を使い回す）
- Test: `engine/tests/advisor_strategy.rs`

**Interfaces:**
- Produces:
  ```rust
  pub struct ProductionPlan { pub basis: PurchaseBasis, pub now: Vec<Purchase>, pub later: Planned<Vec<LaterPurchase>>, pub saving: Option<Saving>, pub funds_left: u32, pub unfilled: Vec<UnfilledNeed> }
  #[serde(rename_all = "snake_case")] pub enum PurchaseBasis { Final, Estimate }   // 部隊が動き終わっているか
  pub struct Purchase { #[serde(rename = "move")] pub mv: ProposedMove, pub label: String, pub cost: u32, pub purpose: Option<ProductionReason> }
  pub struct LaterPurchase { pub turns_ahead: u32, pub site: Cell, pub unit_type: UnitTypeKey, pub cost: u32, pub operation: &'static str, pub anchor: Cell }
  pub struct Saving { pub amount: u32, pub unit_types: Vec<UnitTypeKey> }          // 取り置いた資金と、その目当ての兵種
  pub struct UnfilledNeed { pub operation: &'static str, pub anchor: Cell, pub slot: &'static str, pub amount: u32, pub reason: &'static str }
  ```

決まり:
- 提案が生産か手番の終了なら `Final`。`TrialBoard` で提案を実行してから続きを買う。それ以外は `Estimate` で、施設を空けてから買う。
- 次の手番以降の予定は、`rolling_combat_plans` の `build_turn > 0`。同じ施設と手番が重なるときは、先の作戦のものだけを返す。
- 不足は、要求が 1 以上で、島の作戦の購入が引き受けたもの（`CoveredByCampaign`）を除く。
- 生産の記録も購入もなければ「計画なし」。

- [ ] **Step 1: 失敗するテストを書く**
  ```rust
  #[test] fn asking_for_the_strategy_changes_nothing() {
      // map_1・3・6 を 5 ターン。毎手で戦略を聞く対局と聞かない対局で、両軍の命令がすべて一致し、聞く前後で盤面が同じ
  }
  #[test] fn final_purchases_are_what_v4_buys() { /* basis が Final の now と、その手番に実行された残りの購入が一致 */ }
  #[test] fn purchases_after_a_manual_purchase_use_the_rest() { /* 自分で 1 つ買った後: 使った施設がなく、費用の合計が残りの資金以内 */ }
  #[test] fn later_purchases_are_planned_only_where_v4_plans_them() { /* map_3 で planned の手番があり、map_1 は常に none */ }
  ```
- [ ] **Step 2: 失敗を確かめる**
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる**
- [ ] **Step 5: コミット** — `feat(advisor): この手番の購入の見込みと、先の予定・貯金・不足を返す (Refs #33)`

---

### Task 7: WASM と MCP、計測、文書

**Files:**
- Modify: `engine/src/advisor/json.rs`（`strategy_json`）、`engine/src/wasm.rs`（`advisor_strategy`）、`mcp-server/src/main.rs`（`get_strategy`）、`scripts/advisor_timing.mjs`、`engine/tests/advisor_strategy.rs`、設計書の 6.9 と 11 章、`docs/07-project-management/ROADMAP.md`

- [ ] **Step 1: 失敗するテストを書く** — MCP の `advisor_tools_need_an_opt_in` と `advisor_tools_work_after_opt_in` に `get_strategy` を足す。1 ターン目に `strategy.victory.value.route` が「敵の首都の占領」、`strategy.production.status` が `planned`
- [ ] **Step 2: 実装して通す** — `cargo test -p mcp-server`
- [ ] **Step 3: 見込みの当たり方を測るテストを書く** — `#[ignore] purchase_forecast_accuracy`。上の 9 マップを種 1 と 2 で 8 ターン。`assert!(by_type >= 0.80)`、部隊が動き終わった後の一致は 100%
- [ ] **Step 4: 時間を測る** — `advisor_timing.mjs` に戦略の 1 回目と 2 回目を足し、`pnpm build:wasm` の後に実行する
- [ ] **Step 5: 通常の AI が変わらないことを確かめる** — `main` とこのブランチの `mcp-server` で、V4 対 V4、ヘックス、種 1〜4、20 ターンの行動列と手番ごとの盤面を比べる（map_1・map_3・map_6・map_42）。期待: 16 局すべてで一致し、手番あたりの思考時間の中央値の差が 5% 以内
- [ ] **Step 6: 文書を直す** — 設計書 6.9 に「決めたこと」の 1〜4 と計測した値を書く
- [ ] **Step 7: 全体を確かめる** — `cargo test`、`cargo clippy --all-targets --all-features -- -D warnings`、`cargo fmt --all -- --check`、`pnpm -C web test`、`pnpm -C web lint`、`pnpm -C web build`
- [ ] **Step 8: コミット** — `feat(advisor): 戦略を WASM と MCP から使えるようにする (Refs #33)`

## 設計書との対応

| 設計書 10.3 の条件 | タスク |
|---|---|
| WASM と MCP から使える | 7 |
| 3 種類のマップで 4 項目が返り、記録がなければ「計画なし」 | 4、5、6 |
| 所有者・座標・種類が盤面と一致し、計画にない拠点を区別する | 5 |
| 占領完了までの手番数が、小さな盤面で正しい | 1、5 |
| 見込みを求めても、盤面とその後の V4 の手が変わらない | 2、6 |
| 動き終わった盤面では、見込みが実際の購入と一致する | 2、6 |
| かかる時間の計測 | 7 |
