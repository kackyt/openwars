# 助言出力と基本の理由（#33 の PR 1）Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 盤面分析、候補一覧、手の比較、許可された手の実行を、理由つきで `engine` から取り出し、WASM と MCP サーバーから使えるようにする。

**Architecture:** 対局中の盤面には触れず、同じ命令を受け取って同じ状態を保つ「控えの盤面」（2 つ目の `World`）を持つ。助言の V4 は控えの盤面だけで動かし、命令を実行せずに取り出して提案にする。対局の進行は新しい `GameSession` に集め、`wasm.rs` はその薄い窓口にする。

**Tech Stack:** Rust 2024、bevy_ecs 0.15.4、serde / serde_json、thiserror、wasm-bindgen、rmcp。

**Spec:** `docs/superpowers/specs/2026-12-25-llm-advisor-design.md`（6 章、10.1）

## 控えの盤面にする理由

2026-12-25 に、プロジェクトオーナーがこの方式を承認した。設計書の方式 1 は「対局中のエンジンに V4 の計画を持たせる」としていたが、次の 2 つの理由で変える。

**1. 簡単に作れる**

- V4 に控えの盤面で打たせ、出てきた命令を読んで捨てれば提案になる。V4 の命令の出口を変えなくてよい。
- 提案が断られたとき、直すのは控えの計画だけで済む。対局中の AI の状態を巻き戻さなくてよい。
- 対局中の `World` に助言が書き込む経路がないので、設計書 6.7 の 1、3、6、7 が構造で守られる。

**2. 敵 AI の手が変わらない**

人間側の手順を固定し、「P1 を V4 が考えた対局」と「同じ手順を外から入力した対局」で、敵 V4 の手を比べた（map_1 は種 1 と 2、map_2・map_3・map_5・map_6 は種 1）。

- 6 局中 5 局では、比べた範囲の敵の手がすべて同じだった。map_3 では、14 ターン目に変わった。
- 乱数のためではない。乱数を使うのは `combat.rs` のダメージ計算だけで、食い違いは、その手番でまだ攻撃が 1 回もないときに起きた。
- 13 ターン目の終わりまで、敵の計画の記録で違ったのは、分隊や作戦の番号だけだった。両軍が 1 つの連番を使うので、人間側の分隊が増えると敵側の番号がずれる。14 ターン目に、輸送部隊 1 つの割り当てが変わった。どの行が原因かは特定していない。

同じ命令列を渡した 2 つの対局は、6 局とも比べた範囲で、部隊の ID、位置、HP、搭載、拠点、資金まで一致していた。控えの盤面が対局とずれないことの裏付けになる。

不採用にした方式 2（セーブデータからの複製）の難点は当てはまらない。V4 の計画は、控えの盤面に手番をまたいで残る。乱数の種は同じだが、V4 の判断は種を読まず、提案は実行せずに捨てるので、実際のダメージは漏れない。負担は、盤面 1 つ分のメモリと、命令ごとの処理が 2 回分になることである。

## Global Constraints

- 対局中の `World` を、助言の処理で変更しない。助言の関数が対局側を受け取るときは `&World` だけにする。
- 助言は、対局設定に関係なく常に V4 が行う。対局側の `PlayerAiSettings` を書き換えない。
- 同じ盤面の版への同じ問い合わせには、同じ結果を返す。
- HP は内部の値（0〜100）と表示用の値（0〜10、`Damagable::get_display_hp()`）の両方を返す。G 換算は補助とする。
- 戦闘は `engine/src/systems/combat.rs` のルールに従う。撃破する攻撃にも反撃は来る（反撃は攻撃前の防御側 HP で計算）。間接攻撃には反撃がなく、移動した手番には撃てない。実際のダメージは「基礎 ＋ 0〜10」、期待値は「基礎 ＋ 5」、確定撃破は基礎が敵の HP 以上のときだけ。
- 記録がない理由は作らず、「記録なし」と返す。評価点を勝率として扱わない。
- 部隊の ID は 10 進の文字列で出力する。外から来た ID は `Entity::try_from_bits` で読む（`Entity::from_bits` は不正な値で panic し、Worker ごと止まる）。
- V1〜V4、V100、V200 の行動を変えない。V4 の調整値、マップ名、座標による分岐を足さない。
- ソースコードに日本語のコメントを入れる。Newtype を使い、`UnitId` などの既存の型を優先する。
- パッケージ管理は `pnpm` だけを使う。
- 各タスクの終わりに `cargo fmt --all -- --check` と `cargo clippy --all-targets --all-features -- -D warnings` を通す。
- コミットメッセージの末尾に `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>` を付ける。

## Review Focus

1. **部隊を動かしただけで行動を決めていないとき**に助言を聞く（`HasMoved` が立ち、`ActionCompleted` は立っていない）→ その部隊を動かす提案をせず、合法な手を返す。Task 5 で確かめる。
2. **手番の途中のセーブをロードした直後**に助言を聞く（行動済みの部隊、搭載中の部隊を含む）→ 控えの盤面が一致し、合法な手を返す。Task 2 と Task 5 で確かめる。
3. **決着した後**に問い合わせる → panic せず、「対局が終わっています」を返す。Task 5 で確かめる。
4. **比較に、壊れた ID、敵の部隊、マップの外のマス、同じ手の重複**を渡す → panic せず、手ごとに理由を返す。Task 4 と Task 7 で確かめる。
5. **部隊が 1 つもない 1 ターン目**に聞く → 生産を提案する。Task 5 で確かめる。

## File Structure

| ファイル | 役割 |
|---|---|
| `engine/src/session/command.rs`（新規） | 命令イベント 11 種を 1 つの列挙型にまとめ、送る・読む・捨てる |
| `engine/src/session/mod.rs`（新規） | `GameSession`。命令の実行、AI の 1 手、助言への伝達 |
| `engine/src/advisor/mod.rs`（新規） | `Advisor` の公開 API、盤面の版、エラー |
| `engine/src/advisor/mirror.rs`（新規） | 控えの盤面と、対局側との一致の確認 |
| `engine/src/advisor/moves.rs`（新規） | 手の型、命令との変換、合法性の判定 |
| `engine/src/advisor/proposal.rs`（新規） | V4 を 1 手進めて提案を取り出す |
| `engine/src/advisor/reason.rs`（新規） | 判断の記録から理由と短い文を組み立てる |
| `engine/src/advisor/facts.rs`（新規） | 手ごとの事実と見積もり |
| `engine/src/advisor/candidates.rs`（新規） | 候補一覧 |
| `engine/src/advisor/analysis.rs`（新規） | 盤面分析 |
| `engine/src/ai/decision_record.rs`（新規） | V4 がどの層で決めたかの記録 |
| `engine/src/ai/v4/threat_forecast.rs`（新規） | 敵 1 部隊を 1 回と数える脅威の予測 |
| `engine/src/wasm.rs` | `GameSession` への窓口。助言の関数を足す |
| `mcp-server/src/main.rs` | 助言の 4 ツールを足す |

---

### Task 1: 命令の型と対局セッション

**Files:**
- Create: `engine/src/session/mod.rs`, `engine/src/session/command.rs`
- Modify: `engine/src/events/mod.rs`（命令 11 種に `PartialEq, Eq` を足す）、`engine/src/lib.rs`（`pub mod session;`）、`engine/src/systems/movement.rs`、`engine/src/wasm.rs`
- Test: `engine/tests/session_commands.rs`

**Interfaces:**
- Produces:
  ```rust
  // session/command.rs — 要素は events の同名の構造体をそのまま包む
  pub enum GameCommand { Move(..), Attack(..), Capture(..), Merge(..), Produce(..), Wait(..), Supply(..), Load(..), Unload(..), NextPhase, UndoMove }
  pub fn send_commands(world: &mut World, commands: &[GameCommand]);
  pub fn pending_commands(world: &World) -> Vec<GameCommand>;      // まだ実行していない命令（Events::iter_current_update_events）
  pub fn discard_pending_commands(world: &mut World);              // Events::clear

  // session/mod.rs
  pub struct StepOutcome { pub destroyed: Vec<Entity> }            // 合流で消えた部隊は含めない
  pub struct AiStep { pub acted: bool, pub outcome: StepOutcome }
  impl GameSession {
      pub fn new(master: &MasterDataRegistry, map_name: &str, topology: GridTopology, seed: Option<u64>) -> Result<Self, SetupError>;
      pub fn from_save(save: &str, master: &MasterDataRegistry) -> Result<Self, SaveError>;
      pub fn world(&self) -> &World;
      pub fn world_mut(&mut self) -> &mut World;
      pub fn submit(&mut self, commands: &[GameCommand]) -> StepOutcome;
      pub fn step_ai(&mut self) -> AiStep;                          // 手番の軍の AI を 1 手進める
  }

  // systems/movement.rs
  pub fn reachable_tiles_for(world: &mut World, unit: Entity) -> BTreeSet<(usize, usize)>; // 移動済みなら現在地だけ
  ```

- [ ] **Step 1: 失敗するテストを書く**

  `engine/tests/session_commands.rs`:
  ```rust
  #[test]
  fn discarding_ai_commands_leaves_the_board_unchanged() {
      // map_1、P1=V4。execute_ai_turn の直後
      assert!(!pending_commands(&world).is_empty());
      let units_before = unit_rows(&mut world); // (ID, 位置, HP, 行動済み)
      discard_pending_commands(&mut world);
      schedule.run(&mut world);
      assert!(pending_commands(&world).is_empty());
      assert_eq!(unit_rows(&mut world), units_before);
  }

  #[test]
  fn session_plays_the_same_game_as_the_plain_loop() {
      // map_1、種 1、V4 対 V4、3 ターン。片方は execute_ai_turn + schedule.run、片方は step_ai
      assert_eq!(session_commands, plain_commands);
      assert_eq!(session_units, plain_units);
  }

  #[test]
  fn reachable_tiles_of_a_moved_unit_are_its_own_cell() {
      assert_eq!(reachable_tiles_for(&mut world, moved_unit), BTreeSet::from([(x, y)]));
  }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --test session_commands`。期待: `session` が見つからずコンパイルエラー
- [ ] **Step 3: 上の型と関数を実装する**

  `submit` は「`send_commands` → `schedule.run` → `UnitDestroyedEvent` と `UnitMergedEvent` を読む → `setup::update_all_events`」の順に行う。`step_ai` は `execute_ai_turn` の後に同じ処理をする。今の `wasm.rs` の `execute_ai_turn` と同じ結果にする。
- [ ] **Step 4: 通ることを確かめる** — 同じコマンドで `3 passed`
- [ ] **Step 5: `wasm.rs` を `GameSession` の窓口にする**

  `WasmEngine { session: GameSession }` にする。`submit_*` は `GameCommand` を作って `session.submit` を呼ぶ。部隊の ID は `fn parse_unit(id: &str) -> Option<Entity>`（`try_from_bits`）で読み、不正なら何もせず今と同じ JSON を返す。`get_reachable_cells` は `reachable_tiles_for` を使う。画面から使われていない `end_turn` は消す。戻り値の JSON の形は変えない。
- [ ] **Step 6: WASM と Web を確かめる** — `pnpm build:wasm && pnpm -C web test && pnpm -C web build`。期待: すべて成功
- [ ] **Step 7: コミット** — `refactor(engine): 命令の実行を GameSession に集める (Refs #33)`

---

### Task 2: 控えの盤面

**Files:**
- Create: `engine/src/advisor/mod.rs`, `engine/src/advisor/mirror.rs`
- Modify: `engine/src/lib.rs`（`pub mod advisor;`）、`engine/src/session/mod.rs`、`docs/superpowers/specs/2026-12-25-llm-advisor-design.md`
- Test: `engine/tests/advisor_mirror.rs`, `engine/tests/support/advisor_game.rs`

**Interfaces:**
- Consumes: Task 1 の `GameCommand`、`send_commands`、`pending_commands`、`GameSession`
- Produces:
  ```rust
  #[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
  pub struct BoardVersion(pub u64);

  #[derive(Debug, thiserror::Error, PartialEq, Eq)]
  pub enum AdvisorError {
      #[error("盤面が変わりました。もう一度聞いてください")] StaleBoard { requested: BoardVersion, current: BoardVersion },
      #[error("対局が終わっています")] GameOver,
      #[error("助言用の盤面が対局とずれました")] OutOfSync,
      #[error("知らない手です")] UnknownMove,
      #[error("提案できる手が見つかりません")] NoProposal,
      #[error("{0}")] IllegalMove(IllegalMove),                    // Task 4 で足す
  }

  impl Advisor {
      pub fn for_new_game(real: &World, master: &MasterDataRegistry, map_name: &str, topology: GridTopology) -> Result<Self, SetupError>;
      pub fn from_save(save: &str, master: &MasterDataRegistry) -> Result<Self, SaveError>;
      pub fn observe(&mut self, commands: &[GameCommand]);          // 対局側で実行した命令を控えにも適用し、版を 1 進める
      pub fn version(&self) -> BoardVersion;
      pub fn check_sync(&self, real: &World) -> Result<(), AdvisorError>;
  }
  impl GameSession { pub fn advisor_mut(&mut self) -> (&World, &mut Advisor); }
  // tests/support/advisor_game.rs
  pub fn session(map: &str, seed: u64, p1: AiVersion, p2: AiVersion) -> GameSession;
  ```

- [ ] **Step 1: 失敗するテストを書く**
  ```rust
  #[test]
  fn mirror_follows_every_step_of_ai_games() {
      for (map, turns) in [("map_1", 6), ("map_3", 3)] {
          let mut game = session(map, 1, AiVersion::V4, AiVersion::V4);
          while turn(&game) <= turns {
              game.step_ai();
              let (real, advisor) = game.advisor_mut();
              assert_eq!(advisor.check_sync(real), Ok(()));
          }
      }
  }

  #[test]
  fn mirror_follows_a_game_loaded_in_the_middle_of_a_turn() {
      // map_3 を 4 ターン目の途中（行動済みの部隊と搭載中の部隊がある所）で書き出して読み込む
      // 読み込み直後と、その後 1 手番の毎手で check_sync == Ok(())
  }

  #[test]
  fn a_board_changed_behind_the_session_is_reported() {
      game.world_mut().resource_mut::<Players>().0[0].funds += 1;
      assert_eq!(advisor.check_sync(real), Err(AdvisorError::OutOfSync));
  }

  #[test]
  fn version_advances_once_per_submitted_step() {
      assert_eq!(after.0, before.0 + 1);
  }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --test advisor_mirror`。期待: `advisor` が見つからずコンパイルエラー
- [ ] **Step 3: `Advisor` と控えの盤面を実装する**

  控えは対局と同じ初期化で作り、`GameRng` の種を対局側から写し、全プレイヤーの `PlayerAiSettings` を V4 にする。`check_sync` が比べるのは、部隊（ID、軍、兵種、位置、HP、燃料、弾、移動済み、行動済み、搭載）、拠点（位置、所有者、占領値）、資金、`GameRng.seed`、`MatchState`。AI の Resource は比べない。
- [ ] **Step 4: `GameSession` から伝える** — `submit` は送った命令を、`step_ai` は `execute_ai_turn` の直後・`schedule.run` の前に読んだ `pending_commands` を、実行後に `advisor.observe` へ渡す
- [ ] **Step 5: 通ることを確かめる** — 同じコマンドで `4 passed`
- [ ] **Step 6: 設計書を実装に合わせる** — 4 章の方式 1、5 章の構成図、6.7 の末尾、11 章の 1 行目に「V4 の計画は、対局と同じ命令を受け取る控えの盤面に持たせる」と、上の「控えの盤面にする理由」の計測結果を書く
- [ ] **Step 7: コミット** — `feat(advisor): 対局と同じ命令を受け取る控えの盤面を追加する (Refs #33)`

---

### Task 3: 判断の記録

**Files:**
- Create: `engine/src/ai/decision_record.rs`
- Modify: `engine/src/ai/mod.rs`、`engine/src/ai/runtime/action_log.rs`、`engine/src/ai/runtime/turn.rs`、`engine/src/ai/tactics/v2.rs:212`、`engine/src/ai/tactics/small_map.rs`（`EvaluatedActions::choose_ranked`）
- Test: `engine/src/ai/decision_record.rs` の `tests`

**Interfaces:**
- Produces:
  ```rust
  #[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
  pub enum DecisionLayer { /* 下の表の 33 種 */ }
  impl DecisionLayer {
      pub const ALL: [DecisionLayer; 33];
      pub fn log_name(self) -> &'static str;      // 今の診断ログの文字列。変えない
      pub fn description(self) -> &'static str;   // 下の表の説明
  }
  pub(crate) struct TacticsChoice { pub priority: ActionPriority, pub score: i32 }
  pub(crate) struct DecisionRecord { pub layer: Option<DecisionLayer>, pub tactics: Option<TacticsChoice> }
  pub(crate) fn capture<T>(run: impl FnOnce() -> T) -> (T, DecisionRecord);
  impl ActionPriority { pub(crate) fn description(self) -> Option<&'static str>; }  // Normal だけ None
  ```

`note_layer` と `traced` の引数を `&'static str` から `DecisionLayer` に変える。`traced` で記録した層は、後から来る `Tactics` より優先する。

| 列挙子 | `log_name` | 説明 |
|---|---|---|
| `ArtilleryDuel` | `artillery_duel` | 対岸の敵と撃ち合うため、間接部隊の射撃と位置取りを優先しました |
| `EarlyRelief` | `early_relief` | 生産施設をふさいでいるので、場所を空けます |
| `Naval` | `naval` | 戦艦は動くと撃てないので、射撃と位置取りを先に決めました |
| `PortRelief` | `port_relief` | 港や空港をふさいでいるので、場所を空けます |
| `FormingCapture` | `forming_capture` | 乗船を待つ間に、足元の拠点を占領します |
| `IndirectFirst` | `indirect_first` | 間接攻撃は反撃を受けません。先に削ると、後の直接攻撃が受ける反撃も小さくなります |
| `Ferry` | `ferry` | 砲台を、撃てる位置へ運びます |
| `GunSiteBlocker` | `gun_site_blocker` | 砲台を置く場所を空けます |
| `GunGuard` | `gun_guard` | 敵が砲台の隣へ入れないように、マスをふさぎます |
| `GunScreen` | `gun_screen` | 砲台の予定地の前に、守りの部隊を送ります |
| `FieldResupply` | `field_resupply` | 消耗した味方へ補給に向かいます |
| `SupplyStandby` | `supply_standby` | 安全な所から補給するか、補給の要る味方の近くで待ちます |
| `CarrierDrop` | `carrier_drop` | 運んできた歩兵を、拠点の近くで降ろします |
| `Sealift` | `sealift` | 離れた陸地の部隊を、船やヘリで運びます |
| `TransportStep` | `transport_step` | 輸送の予定を 1 つ進めます |
| `Tactics` | `normal` | 通常の戦術で、いちばん評価の高い手です |
| `Reassigned` | `reassigned` | 任務を終えた部隊に、次の仕事を割り当てました |
| `LateRelief` | `late_relief` | 前へ進めなかったので、生産施設の場所を空けます |
| `FinalFerry` | `final_ferry` | 味方が場所を空けるのを待ってから、砲台の輸送を決めました |
| `KeepReturn` | `keep_return` | 燃料が切れる前に帰れるよう、航空機を空港か帰れる所へ動かします |
| `NavalAfter` | `naval_after` | ほかの部隊が動いた後に残った敵を、戦艦で撃ちます |
| `SureKillFinish` | `sure_kill_finish` | 前の攻撃で削った敵に、とどめを刺します |
| `ClearBlockers` | `clear_blockers` | 守るべき線に入り込んだ敵を、先に倒します |
| `CapturePlan` | `capture_plan` | 占領と守りを、歩兵に割り当てた結果です |
| `AirCorridor` | `air_corridor` | 航空部隊の通り道をふさぐ敵を、先に倒します |
| `Softening` | `softening` | 味方がとどめを刺せるように、先に削ります |
| `SureKill` | `sure_kill` | 乱数が最小でも倒しきれる攻撃です |
| `LineEntry` | `line_entry` | 守る線のマスに入ります |
| `HomeDefense` | `home_defense` | 本拠に近づく敵に備えます |
| `SquadAction` | `squad_v4` | 分隊の任務に沿った手です |
| `LineHolder` | `holder` | 守る線の部隊を、最後に動かしました |
| `Production` | `production` | 生産の計画に沿った購入です |
| `EndTurn` | `end_turn` | 動かす部隊も、作る部隊も残っていません |

| `ActionPriority` | 説明 |
|---|---|
| `SupportAdvance` | 前衛が開いた後ろの射撃位置へ、間接部隊を進めます |
| `RouteAdvance` | 首都への進軍路に沿って前進します |
| `CaptureAdvance` | 担当の拠点へ近づきます |
| `StrategicTargetFallback` | 作戦に必要な攻撃です。ほかに有利な標的はありません |
| `TacticalMerge` | 傷ついた部隊どうしを合流させ、戦力を立て直します |
| `FavorableLocalTarget` | 近くにいる、相性のよい敵を攻撃します |
| `FavorableStrategicTarget` | 作戦の標的で、相性もよい敵を攻撃します |
| `AssaultStrike` | 突破する相手への直接攻撃です |
| `AssaultSupportFire` | 突破する相手を先に削り、進む道を開きます |
| `EnemyProductionBlockade` | 敵の生産施設に入り、補充を止めます |
| `CaptureExecution` | 担当の拠点を占領します |
| `ProductionSiteRelief` | 埋まった生産施設の場所を、1 つ空けます |

- [ ] **Step 1: 失敗するテストを書く**
  ```rust
  #[test]
  fn every_layer_has_a_description_and_a_unique_log_name() { /* ALL を走査: 説明が空でない、log_name の重複なし */ }

  #[test]
  fn every_v4_decision_is_recorded_with_its_layer() {
      // map_1 を 5 ターン、map_6 を 2 ターン、V4 対 V4。毎手 capture で包む
      let (action, record) = capture(|| execute_ai_turn(&mut world, active));
      assert!(record.layer.is_some(), "{action:?}");
      if action.is_none() { assert_eq!(record.layer, Some(DecisionLayer::EndTurn)); }
  }

  #[test]
  fn nothing_is_recorded_outside_capture() { /* capture の外で 1 手進めた後、空の capture の layer が None */ }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --lib decision_record`。期待: コンパイルエラー
- [ ] **Step 3: 実装する** — 記録は `thread_local`。`capture` の外では何も書かず、文字列も作らない。生産は `issue_production_command`、手番終了は `turn.rs` の `end_turn` で記録する。小規模マップの優先度と点数は `EvaluatedActions::choose_ranked` で記録する
- [ ] **Step 4: 通ることを確かめる** — 同じコマンドで `3 passed`。続けて `cargo test -p engine --test ai_determinism --test ai_architecture_baseline --test ai_decision_contracts` がすべて成功
- [ ] **Step 5: 診断ログが変わらないことを確かめる** — 変更前後の `mcp-server` で `OPENWARS_ACTION_LOG=1`、map_6 と map_1、種 1、9 ターンの V4 対 V4 を動かし、`ACTION` の行を `diff` する。期待: 差分なし
- [ ] **Step 6: コミット** — `feat(ai): V4 がどの判断で手を決めたかを正式な記録にする (Refs #33)`

---

### Task 4: 手の型と合法性

**Files:**
- Create: `engine/src/advisor/moves.rs`
- Modify: `engine/src/advisor/mod.rs`
- Test: `engine/tests/advisor_moves.rs`

**Interfaces:**
- Consumes: `GameCommand`、`reachable_tiles_for`
- Produces:
  ```rust
  pub struct UnitKey(pub Entity);        // JSON では 10 進の文字列
  pub struct UnitTypeKey(pub UnitType);  // JSON では今の get_units と同じ小文字（例 "bcopters"）
  #[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)] pub struct Cell { pub x: usize, pub y: usize }

  #[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
  #[serde(tag = "kind", rename_all = "snake_case")]
  pub enum ProposedMove {
      Wait { unit: UnitKey, to: Cell }, Attack { unit: UnitKey, to: Cell, target: UnitKey },
      Capture { unit: UnitKey, to: Cell }, Supply { unit: UnitKey, to: Cell, target: UnitKey },
      Merge { unit: UnitKey, to: Cell, target: UnitKey }, Load { unit: UnitKey, to: Cell, transport: UnitKey },
      Drop { unit: UnitKey, to: Cell, cargo: UnitKey, drop_to: Cell },
      Produce { site: Cell, unit_type: UnitTypeKey }, EndTurn,
  }
  impl ProposedMove {
      pub fn to_commands(&self, player: PlayerId) -> Vec<GameCommand>;
      pub fn from_commands(commands: &[GameCommand]) -> Option<Self>;
      pub fn label(&self, world: &World) -> String;   // 例「戦闘ヘリ (10,10) → (11,7) 装甲車を攻撃」
  }
  pub fn validate(world: &mut World, mv: &ProposedMove) -> Result<(), IllegalMove>;  // 控えの盤面に対して呼ぶ
  ```
  `IllegalMove`（`thiserror`、`Serialize`）と文面: `NotYourUnit`「自軍の部隊ではありません」、`UnknownUnit`「その部隊はいません」、`AlreadyActed`「行動済みです」、`OutOfMoveRange`「移動範囲の外です」、`OutOfAttackRange`「攻撃が届きません」、`IndirectAfterMove`「間接攻撃は、移動した手番には撃てません」、`NotCapturable`「占領できる拠点ではありません」、`InvalidPartner`「その相手には実行できません」、`FacilityUnavailable`「その施設では今は作れません」、`UnitNotProducible`「その施設では作れない部隊です」、`InsufficientFunds`「資金が足りません」

- [ ] **Step 1: 失敗するテストを書く** — 平地 12×12・スクエアの盤面に部隊を置く補助関数を `tests/support/advisor_game.rs` に足す（`safe_advance.rs` のテストの `fixture` / `unit_of` と同じ作り）
  ```rust
  #[test] fn commands_round_trip_for_every_kind() { assert_eq!(ProposedMove::from_commands(&mv.to_commands(P1)), Some(mv)); }  // 9 種すべて
  #[test] fn indirect_attack_after_moving_is_rejected() { assert_eq!(validate(&mut w, &gun_moves_then_fires), Err(IllegalMove::IndirectAfterMove)); }
  #[test] fn broken_requests_get_a_reason_instead_of_a_panic() {
      // 存在しない ID、敵の部隊、マップの外 (99, 99)、行動済みの部隊、資金不足の生産
      // それぞれ UnknownUnit / NotYourUnit / OutOfMoveRange / AlreadyActed / InsufficientFunds
  }
  #[test] fn unit_keys_are_strings_in_json() { assert_eq!(json["unit"], "4294967399"); assert!(serde_json::from_str::<UnitKey>("\"0x\"").is_err()); }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --test advisor_moves`。期待: コンパイルエラー
- [ ] **Step 3: 実装する** — 行動の可否は `systems::action::get_available_actions_at` と `combat::get_attackable_targets_at` / `supply::…_at` / `merge::…_at` / `transport::…_at` に、生産は `production::can_produce_at_tile` と `MasterDataRegistry::can_produce_unit` に任せ、ルールを書き直さない
- [ ] **Step 4: 通ることを確かめる** — `4 passed`
- [ ] **Step 5: コミット** — `feat(advisor): 手の型と合法性の判定を追加する (Refs #33)`

---

### Task 5: 提案と基本の理由

**Files:**
- Create: `engine/src/advisor/proposal.rs`, `engine/src/advisor/reason.rs`
- Modify: `engine/src/advisor/mod.rs`、`engine/src/ai/runtime/state.rs`
- Test: `engine/tests/advisor_proposal.rs`

**Interfaces:**
- Consumes: Task 2〜4
- Produces:
  ```rust
  // ai/runtime/state.rs — 手番の計画だけを捨てる（分隊や作戦など、手番をまたぐ計画は残す）
  pub(crate) fn reset_turn_plan(world: &mut World);

  pub struct Proposal { pub mv: ProposedMove, pub reason: DecisionReason }
  impl Advisor { pub fn propose(&mut self, real: &World) -> Result<&Proposal, AdvisorError>; }

  #[derive(Clone, PartialEq, Debug, Serialize)]
  pub struct DecisionReason {
      pub recorded: bool, pub detail_recorded: bool,      // この PR では detail_recorded は常に false
      pub layer: Option<DecisionLayer>, pub priority: Option<&'static str>, pub score: Option<i32>,
      pub mission: Option<MissionReason>, pub operation: Option<OperationReason>, pub production: Option<ProductionReason>,
      pub summary: String,
  }
  pub struct MissionReason { pub kind: &'static str, pub phase: &'static str, pub target: Option<Cell> }
  pub struct OperationReason { pub purpose: &'static str, pub anchor: Cell, pub planned_completion_turn: Option<u32>, pub continued: bool }
  pub struct ProductionReason { pub operation: &'static str, pub slot: &'static str, pub anchor: Cell }
  ```

`propose` の決まり:
- 控えの盤面で `capture(|| execute_ai_turn(..))` を呼び、`pending_commands` を読んでから `discard_pending_commands` で捨てる。命令がないのに `Some` が返った場合（買えなかった生産案の記録だけのとき）と、`validate` が `Err` の場合は、最大 64 回まで次の 1 手を求める。
- 同じ版では最初の結果を使い回す。
- `observe` に渡された命令が提案と完全に同じなら、計画をそのまま続ける。違えば `reset_turn_plan` を呼んでから適用する。
- `reset_turn_plan` が消す Resource: `AiActionCooldown`、`AiProductionCooldown`、`AiTurnProgress`、`AiProductionCommandQueue`、`AdoptedTurnPortfolio`、`ProductionTurnState`、`ActionDistanceCache`。
- `continued` は、作戦の `created_turn` が今の手番より前で、かつ直前の自分の手番にも `propose` が呼ばれていたときだけ `true`。

`summary` の組み立て: 優先度の説明があればそれを、なければ層の説明を 1 文目にする。任務の目標があれば「任務は{任務}、目標は ({x},{y}) です。」を続ける。生産は「{作戦}のための{役割}です。」を続ける。記録がなければ「記録なし」だけにする。
任務: 攻撃 / 占領 / 防衛 / 予備 / 輸送。段階: 編成中 / 移動中 / 実行中 / 完了 / 乗せる / 運ぶ / 降ろす / 戻る。作戦: 島の占領 / 島の防衛 / 首都の攻略（生産は 防衛 / 占領 / 首都の攻略）。役割: 迎撃 / 輸送 / 占領 / 戦闘。

- [ ] **Step 1: 失敗するテストを書く**
  ```rust
  #[test] fn asking_repeatedly_changes_nothing_and_gives_the_same_answer() {
      // propose を 3 回。real の部隊・拠点・資金・種・行動済み・手番が前後で同じ、check_sync == Ok、3 回とも同じ手
  }
  #[test] fn accepting_every_proposal_equals_v4_playing_the_turn() {
      // (map_1, 4 ターン), (map_6, 2 ターン), (map_3, 2 ターン)。P2 は V1
      // 片方は提案を submit し続け、片方は P1=V4 の step_ai。P1 の命令列が完全に一致
      assert_eq!(advised_commands, v4_commands);
  }
  #[test] fn asking_for_advice_never_changes_the_enemy() {
      // map_1、P2=V4、5 ターン。同じ P1 の命令列を、毎手 propose する対局としない対局で submit し、P2 の命令列を比べる
      assert_eq!(enemy_with_advice, enemy_without_advice);
  }
  #[test] fn proposals_after_manual_moves_are_legal_and_skip_acted_units() {
      // map_1 の 3 ターン目。1 体を提案と違うマスへ動かして待機させるのを 5 回くり返す
      // 毎回: 提案が validate を通り、行動済みの部隊を含まない
  }
  #[test] fn a_unit_moved_but_undecided_is_not_moved_again() { /* Move だけ submit した後の提案が、その部隊を含まない */ }
  #[test] fn advice_works_right_after_loading_mid_turn() { /* Task 2 と同じセーブ。propose が Ok で合法 */ }
  #[test] fn advice_uses_v4_without_touching_the_match_settings() { /* P1=V1 の対局で propose。real の PlayerAiSettings が変わらない */ }
  #[test] fn first_turn_without_units_proposes_production() { assert!(matches!(proposal.mv, ProposedMove::Produce { .. })); }
  #[test] fn finished_game_reports_game_over() { assert_eq!(advisor.propose(real).err(), Some(AdvisorError::GameOver)); }
  #[test] fn every_proposal_explains_itself() { /* map_1 と map_6 の 2 ターン。recorded == true、summary が空でない */ }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --test advisor_proposal`。期待: コンパイルエラー
- [ ] **Step 3: 実装する** — 任務は `SquadManager`、作戦は `VictoryRoadmapRegistry::operations_for`（担当の部隊に含まれるもの）、生産は `ProductionTraceDiagnostics` の施設と兵種が一致する記録から引く
- [ ] **Step 4: 通ることを確かめる** — `10 passed`
- [ ] **Step 5: 長い対局のテストを足す** — `#[ignore]` で `long_games_keep_the_enemy_unchanged`（map_3 と map_6、種 1、16 ターン。漏れが見つかった場面を含む）。`cargo test -p engine --release --test advisor_proposal -- --ignored` が成功
- [ ] **Step 6: コミット** — `feat(advisor): V4 の手を実行せずに、理由つきで提案する (Refs #33)`

---

### Task 6: 脅威の予測

**Files:**
- Create: `engine/src/ai/v4/threat_forecast.rs`
- Modify: `engine/src/ai/v4/mod.rs`、`engine/src/ai/v4/capture_completion.rs`（`UnitView`、`units`、`occupancy`、`reachable` を `pub(in crate::ai::v4)` に）、`engine/src/ai/v4/capture_completion/safe_advance.rs`
- Test: `engine/src/ai/v4/threat_forecast.rs` の `tests`

**Interfaces:**
- Produces:
  ```rust
  pub(crate) struct UnitThreat { pub unit: Entity, pub attackers: Vec<Entity>, pub attackers_to_kill: Option<u32>, pub hardest_hit: u32, pub predicted_loss: bool }
  pub(crate) struct ThreatForecast { pub units: Vec<UnitThreat>, pub cells: Vec<(GridPosition, u32)> }
  /// 「この手を打った後」の仮定。enemy_hp が 0 の敵はいないものとして扱う
  pub(crate) struct Assumption { pub unit: Entity, pub position: GridPosition, pub hp: u32, pub enemy_hp: Option<(Entity, u32)> }
  pub(crate) fn forecast(world: &World, player: PlayerId, assumption: Option<&Assumption>) -> ThreatForecast;
  ```

`safe_advance.rs` の `predicted_losses` と `assignable` を新しいファイルへ移し、`survives_with` と `forecast` の両方から使う。`survives_with` の結果は変えない（弾数は今と同じ上限なしの扱い）。`forecast` は敵の実際の弾数を使う。`attackers_to_kill` は、その部隊だけを狙った場合に必要な最小の敵の数（射点の取り合いを含む）。`hardest_hit` は乱数を足さない 1 発の最大ダメージ。`cells` は、敵の攻撃が届くマスと、届く敵の数。

- [ ] **Step 1: 失敗するテストを書く**（平地 12×12・スクエア。歩兵が平地の歩兵に与える基礎ダメージは 43）
  ```rust
  #[test] fn enemies_blocked_by_terrain_are_not_counted() { /* x=5 の列が海。敵歩兵 (6,5)、自軍 (4,5) → units が空、cells に (4,5) なし */ }
  #[test] fn one_enemy_is_used_only_once() { /* 敵 1、隣接する自軍 HP10 が 2 体 → attackers は両方 1、predicted_loss は 1 体だけ */ }
  #[test] fn attackers_need_separate_tiles() { /* 自軍 HP60 の隣で空いたマスが 1 つ、敵歩兵 2 → attackers_to_kill == None */ }
  #[test] fn facts_do_not_depend_on_the_assignment() { /* 開けた場所の自軍 HP60、敵歩兵 2 → attackers_to_kill == Some(2)、hardest_hit == 43 */ }
  #[test] fn assumption_moves_the_unit_and_removes_a_killed_enemy() { /* 敵 HP を 0 と仮定 → units が空 */ }
  #[test] fn an_enemy_without_ammo_is_no_threat() { /* 弾 0 の砲台 → units が空 */ }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --lib threat_forecast`。期待: コンパイルエラー
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `6 passed`。続けて `cargo test -p engine --lib safe_advance` と `cargo test -p engine --test ai_determinism` が成功
- [ ] **Step 5: コミット** — `feat(ai/v4): 敵 1 部隊を 1 回と数える脅威の予測を共通化する (Refs #33)`

---

### Task 7: 手の事実と比較

**Files:**
- Create: `engine/src/advisor/facts.rs`
- Modify: `engine/src/advisor/mod.rs`
- Test: `engine/tests/advisor_compare.rs`

**Interfaces:**
- Consumes: `ProposedMove`、`validate`、`forecast`、`Assumption`
- Produces:
  ```rust
  pub struct HpValue { pub raw: u32, pub display: u32 }
  pub struct HpChange { pub before: HpValue, pub after_min: HpValue, pub after_expected: HpValue, pub after_max: HpValue }
  pub enum KillChance { Certain, Possible, Impossible }
  pub enum CounterStatus { Received, IndirectAttack, CannotCounter }
  pub struct CombatFacts { pub enemy: HpChange, pub own: HpChange, pub kill: KillChance, pub counter: CounterStatus, pub dealt_value: u32, pub received_value: u32 }  // G は期待値
  pub struct CaptureFacts { pub repair: bool, pub points_before: u32, pub points_after: u32, pub turns_to_complete: u32 }
  pub struct ProductionFacts { pub cost: u32, pub funds_after: u32 }
  pub struct Exposure { pub attackers: u32, pub attackers_to_kill: Option<u32>, pub hardest_hit: HpChange, pub predicted_loss: bool }
  pub struct MoveFacts { pub combat: Option<CombatFacts>, pub capture: Option<CaptureFacts>, pub production: Option<ProductionFacts>, pub defense_bonus: Option<u32>, pub exposure: Option<Exposure> }
  pub(crate) fn facts(world: &mut World, mv: &ProposedMove) -> Result<MoveFacts, IllegalMove>;

  pub enum MoveInput { Id { move_id: MoveId }, Direct(ProposedMove) }        // serde(untagged)
  #[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)] pub struct MoveId(pub String);  // "{版}:{番号}"
  pub struct ComparedMove { pub move_id: Option<MoveId>, pub label: String, pub facts: Option<MoveFacts>, pub illegal: Option<IllegalMove>, pub candidate_rank: Option<u32> }
  impl Advisor { pub fn compare(&mut self, real: &World, moves: &[MoveInput]) -> Result<Vec<ComparedMove>, AdvisorError>; }
  ```

`exposure` は、移動先、反撃の期待値を引いた HP、攻撃した敵の期待残り HP を `Assumption` に入れて求める。合法な手には新しい `move_id` を付け、その版の間だけ有効にする。`compare` は 1〜4 手を受け取り、5 手以上は先頭の 4 手だけを見る。

- [ ] **Step 1: 失敗するテストを書く**（平地 12×12・スクエア）
  ```rust
  #[test] fn killing_blow_still_receives_a_counter() {
      // 歩兵 HP100 が 歩兵 HP40 を攻撃
      assert_eq!(c.kill, KillChance::Certain);                       // 基礎 43 >= 40
      assert_eq!((c.own.after_max.raw, c.own.after_min.raw), (82, 72)); // 反撃は攻撃前の HP40 で 18〜28
  }
  #[test] fn kill_that_depends_on_luck_is_possible() { /* HP50 → Possible（43〜53）、HP54 → Impossible */ }
  #[test] fn indirect_fire_receives_no_counter() { /* 砲台が距離 3 の装甲車を攻撃。counter == IndirectAttack、own.before == own.after_min */ }
  #[test] fn capture_progress_uses_display_hp() {
      // HP100・都市 200 → 200→100、2 手番。HP55 → 200→140、4 手番
  }
  #[test] fn hp_is_reported_in_both_scales() { /* raw 44 → display 5、raw 34 → display 4 */ }
  #[test] fn illegal_and_duplicate_moves_are_listed_with_reasons() { /* 壊れた ID、敵の部隊、同じ手 2 つ → 4 件返り、2 件は illegal、2 件は同じ facts */ }
  #[test] fn facts_match_what_actually_happens() {
      // map_1 の V4 対 V4、5 ターン。攻撃ごとに facts を求めてから実行し、UnitAttackedEvent の HP が after_min〜after_max に入る
  }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --test advisor_compare`。期待: コンパイルエラー
- [ ] **Step 3: 実装する** — ダメージは `combat::get_detailed_expected_damage`（反撃は `is_counter = true`）で求め、式を書き直さない
- [ ] **Step 4: 通ることを確かめる** — `7 passed`
- [ ] **Step 5: コミット** — `feat(advisor): 手ごとの事実を計算し、比較できるようにする (Refs #33)`

---

### Task 8: 候補一覧

**Files:**
- Create: `engine/src/advisor/candidates.rs`
- Modify: `engine/src/ai/tactics/scoring.rs`（`BestAction`）、`engine/src/ai/tactics/v2.rs`、`engine/src/ai/tactics/small_map.rs`、`engine/src/ai/runtime/turn.rs`、`engine/src/ai/decision_record.rs`、`engine/src/advisor/mod.rs`
- Test: `engine/tests/advisor_candidates.rs`

**Interfaces:**
- Produces:
  ```rust
  // ai/decision_record.rs — この中で評価したときだけ、部隊ごとに上位 3 手まで残す
  pub(crate) fn with_runners_up<T>(run: impl FnOnce() -> T) -> T;
  // ai/runtime/turn.rs — 手を選ばず、実行経路に合う戦術で評価だけ行う
  pub(crate) struct RankedCommand { pub entity: Entity, pub rank: Rank, pub command: AiCommand }
  pub(crate) fn tactics_candidates(world: &mut World, player: PlayerId) -> Vec<RankedCommand>;

  pub struct Candidate { pub move_id: MoveId, pub label: String, pub mv: ProposedMove, pub rank: u32, pub facts: MoveFacts, pub reason: Option<DecisionReason>, pub score: Option<i32> }
  impl Advisor { pub fn candidates(&mut self, real: &World, limit: usize) -> Result<Vec<Candidate>, AdvisorError>; }  // 既定 5、1〜10 に丸める
  ```

並べ方:
1. 1 番目は `propose` の手。`reason` はこの手にだけ付ける。
2. 残りは `tactics_candidates` を順位の高い順に見て、提案と同じ手、合法でない手、重複を除く。同順位は部隊の位置（行、列）の順。
3. 提案と同じ部隊の最上位と、別の部隊の最上位を、あれば必ず 1 つずつ入れる。残りの枠は順位の順に埋め、2 番目以降を順位の順に並べる。
4. `score` は、提案の層が `Tactics`、`Reassigned`、`SquadAction` のときだけ、全候補に付ける。それ以外では点数を比べられないので付けない。
5. 提案が生産なら、同じ手番に V4 が買う予定の残り（`AiProductionCommandQueue`）、同じ施設で作れて資金の足りる兵種（費用の高い順）で埋める。提案が手番終了なら 1 件だけ返す。

- [ ] **Step 1: 失敗するテストを書く**
  ```rust
  #[test] fn the_proposal_comes_first_and_all_moves_are_legal() { /* map_6 の 4 ターン目。5 件、rank が 1..=5、全手が validate を通り、重複なし */ }
  #[test] fn alternatives_cover_the_same_unit_and_another_unit() { /* 上と同じ盤面で、両方が 1 件以上 */ }
  #[test] fn listing_candidates_does_not_change_later_proposals() { /* 毎手 candidates(5) を呼びながら提案を実行しても、Task 5 の V4 の命令列と一致（map_1 4 ターン、map_6 2 ターン） */ }
  #[test] fn production_candidates_are_affordable_at_the_same_site() { /* map_1 の 1 ターン目 */ }
  #[test] fn end_turn_is_the_only_candidate_when_nothing_is_left() { assert_eq!(list.len(), 1); assert_eq!(list[0].mv, ProposedMove::EndTurn); }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --test advisor_candidates`。期待: コンパイルエラー
- [ ] **Step 3: 実装する** — `BestAction` は `with_runners_up` の中でだけ次点を持つ。外では今と同じ比較 1 回だけにし、次点の `AiCommand` を作らない。`decide_action_ranked` と `evaluate_actions` から評価の部分を取り出して使い、採点を複製しない
- [ ] **Step 4: 通ることを確かめる** — `5 passed`。続けて `cargo test -p engine --test ai_determinism --test ai_decision_contracts` が成功
- [ ] **Step 5: コミット** — `feat(advisor): 上位の候補を理由と事実つきで返す (Refs #33)`

---

### Task 9: 盤面分析

**Files:**
- Create: `engine/src/advisor/analysis.rs`
- Modify: `engine/src/advisor/mod.rs`、`engine/src/ai/v4/mod.rs`（`property_control` から次の関数を公開）、`engine/src/ai/v4/property_control.rs`
- Test: `engine/tests/advisor_analysis.rs`

**Interfaces:**
- Produces:
  ```rust
  // ai/v4/property_control.rs — 次の相手の手番を 1 と数えた、占領完了までの手番数と担当部隊。届かなければ含めない
  pub(crate) struct CaptureThreat { pub property: GridPosition, pub unit: Entity, pub turns: u32 }
  pub(crate) fn capture_threats(world: &World, owner: PlayerId, within_turns: u32) -> Vec<CaptureThreat>;

  pub struct SideStanding { pub player: u32, pub income: i32, pub properties: i32, pub army_value: u32, pub zoc_area: i32, pub value_dealt: i64, pub value_received: i64 }
  pub struct UnitThreatView { pub unit: UnitKey, pub at: Cell, pub attackers: Vec<UnitKey>, pub attackers_to_kill: Option<u32>, pub hardest_hit: HpChange, pub predicted_loss: bool }
  pub struct ThreatCell { pub x: usize, pub y: usize, pub attackers: u32 }
  pub struct PropertyThreatView { pub at: Cell, pub terrain: &'static str, pub by: UnitKey, pub turns: u32 }
  pub struct Opportunity { pub mv: ProposedMove, pub label: String, pub kill: Option<KillChance> }
  pub struct BoardAnalysis { pub own: SideStanding, pub enemy: SideStanding, pub v4_score: BoardMetrics, pub unit_threats: Vec<UnitThreatView>, pub threat_cells: Vec<ThreatCell>, pub property_threats: Vec<PropertyThreatView>, pub kills: Vec<Opportunity>, pub captures: Vec<Opportunity>, pub assumptions: Vec<&'static str> }
  impl Advisor { pub fn analyze(&mut self, real: &World) -> Result<&BoardAnalysis, AdvisorError>; }
  ```

- 手番数は `max(到着, 1) + 占領に必要な回数 − 1`。到着は `capture_arrival_turns`、回数は今の占領値と `capture_power_from_hp` から求める。拠点の危険は 5 手番以内のものを、手番数、行、列の順に返す。
- `army_value` は、費用 × HP ÷ 100 の合計。
- `kills` は敵ごとに、`Certain` を優先し、次に与える価値の大きい 1 手だけを返す。`Impossible` は入れない。`captures` は拠点ごとに 1 手。
- `unit_threats` は、`predicted_loss` が真のもの、`attackers_to_kill` が小さいもの、費用の高いものの順。
- `assumptions` は次の 3 文: 「危険は、今の盤面のまま手番を終えた場合の予測です」「敵 1 部隊の攻撃は、1 手番に 1 回として割り当てています」「V4 の評価点は勝率ではありません」

- [ ] **Step 1: 失敗するテストを書く**
  ```rust
  #[test] fn both_sides_are_summarised() { /* map_1 の開始時。両軍の収入と拠点数が compute_objective_metrics と一致 */ }
  #[test] fn capture_threat_counts_turns_from_the_next_enemy_turn() { /* 平地。敵歩兵 HP100 と自軍の都市(200): 距離 3 → 2、距離 4 → 3、都市の上 → 2 */ }
  #[test] fn an_almost_captured_property_is_more_urgent() { /* 占領値 100、距離 3 → 1 */ }
  #[test] fn listed_kills_and_captures_are_legal() { /* map_6 の 6 ターン目。全手が validate を通る */ }
  #[test] fn analysis_does_not_change_later_proposals() { /* 毎手 analyze を呼びながら提案を実行しても、V4 の命令列と一致（map_1 4 ターン） */ }
  #[test] fn assumptions_are_always_included() { assert_eq!(a.assumptions.len(), 3); }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --test advisor_analysis`。期待: コンパイルエラー
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `6 passed`
- [ ] **Step 5: コミット** — `feat(advisor): 形勢・危険・好機の盤面分析を追加する (Refs #33)`

---

### Task 10: 手の実行と、WASM・MCP の窓口

**Files:**
- Modify: `engine/src/session/mod.rs`、`engine/src/wasm.rs`、`mcp-server/src/main.rs`
- Test: `engine/tests/advisor_execute.rs`、`mcp-server/src/main.rs` の `tests`

**Interfaces:**
- Produces:
  ```rust
  impl GameSession { pub fn execute_move(&mut self, mv: &MoveInput, version: BoardVersion) -> Result<StepOutcome, AdvisorError>; }
  // engine/src/advisor/mod.rs — 文字列の JSON を返す。WASM と MCP の両方が使う
  impl Advisor {
      pub fn analysis_json(&mut self, real: &World) -> String;
      pub fn candidates_json(&mut self, real: &World, limit: usize) -> String;
      pub fn compare_json(&mut self, real: &World, moves_json: &str) -> String;
  }
  ```
  - WASM: `advisor_analyze() -> String`、`advisor_candidates(limit: u32) -> String`、`advisor_compare(moves_json: &str) -> String`、`advisor_execute(request_json: &str) -> String`
  - MCP: `get_board_analysis`、`list_candidates { limit? }`、`compare_moves { moves }`、`execute_move { move, board_version }`。`load_map` に `advisor: Option<bool>`（既定 `false`）を足す。`false` のときは控えを作らず、4 ツールは「load_map を advisor=true で呼んでください」を返す。対戦の計測を遅くしないためである。
  - 成功: `{"board_version": 12, "analysis" | "candidates" | "moves": …}`、実行は `{"board_version": 13, "destroyed": ["…"]}`。失敗: `{"error": {"code": "stale_board", "message": "…", "board_version": 13}}`。`code` は `AdvisorError` の列挙子の snake_case

- [ ] **Step 1: 失敗するテストを書く**
  ```rust
  #[test] fn an_old_version_is_refused_and_nothing_moves() { /* 1 手進めた後に前の版で実行 → StaleBoard、部隊の一覧が前後で同じ */ }
  #[test] fn a_players_own_compared_move_can_be_executed() { /* compare が返した move_id を実行 → その位置に部隊がいる */ }
  #[test] fn executing_the_first_candidate_continues_v4s_plan() { /* candidates()[0] を execute_move で実行し続け、V4 の命令列と一致（map_1 4 ターン） */ }
  #[test] fn malformed_requests_return_an_error_object() { /* "{", "[]", 知らない move_id → error.code がある。panic しない */ }
  ```
  MCP: `advisor_tools_need_an_opt_in`、`advisor_tools_work_after_opt_in`（map_1。分析、候補、比較、実行を 1 回ずつ。`simulate_ai_turn` を挟んだ後も候補が返る）
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --test advisor_execute && cargo test -p mcp-server`。期待: コンパイルエラー
- [ ] **Step 3: 実装する** — 実行は、版の確認 → `validate` → `submit(to_commands)` の順。MCP の `simulate_ai_turn` と `execute_action` は、`schedule.run` の前に読んだ `pending_commands` を実行後に `observe` へ渡す
- [ ] **Step 4: 通ることを確かめる** — engine `4 passed`、mcp-server は既存を含めて成功
- [ ] **Step 5: WASM のビルドを確かめる** — `pnpm build:wasm && pnpm -C web test && pnpm -C web build` が成功
- [ ] **Step 6: コミット** — `feat(advisor): 助言と手の実行を WASM と MCP から使えるようにする (Refs #33)`。#33 は PR 3 まで続くので、コミットと PR に `Closes` を書かない

---

### Task 11: 計測と仕上げ

**Files:**
- Create: `scripts/advisor_timing.mjs`
- Modify: `engine/tests/advisor_threat_accuracy.rs`（新規・`#[ignore]`）、`docs/07-project-management/ROADMAP.md`

- [ ] **Step 1: 脅威の的中率を測るテストを書く** — `advisor_threat_accuracy.rs` に `#[ignore] threat_forecast_accuracy`。map_1・map_2・map_3 の種 1 と 2、map_5・map_6 の種 1（V4 対 V4、最大 20 ターン）で、手番の直前の `forecast` と、その手番の後の実際の撃破を比べ、的中率と、撃破を予測できた割合を表示する。2 つの下限を確かめる
  ```rust
  assert!(precision >= 0.50, "倒されそうの的中率 {precision}");   // 設計時 0.56
  assert!(recall >= 0.65, "撃破を予測できた割合 {recall}");      // 設計時 0.73
  ```
- [ ] **Step 2: 実行する** — `cargo test -p engine --release --test advisor_threat_accuracy -- --ignored --nocapture`。値を PR に書く。下限を割ったら、下限を下げずに原因を調べる
- [ ] **Step 3: WASM での時間を測る** — `scripts/advisor_timing.mjs` は Node で `web/src/wasm/engine.js` を読み込み、map_1・map_3・map_6 を V4 対 V4 で 3・6・10 ターン目まで進め、`advisor_candidates(5)` と `advisor_analyze()` の最初の 1 回と 2 回目の時間を表示する。`node scripts/advisor_timing.mjs` の結果を PR に書く。目標は最初の提案が 1 秒以下。超えたマップがあれば、数値と内訳を書いて報告する
- [ ] **Step 4: 通常の AI が変わらないことを確かめる** — `main` とこのブランチの `mcp-server` で、`scripts/eval_matchup.py` と同じ条件の行動列を比べる（map_1・map_3・map_6、V4 対 V4、種 1〜4、20 ターン）。期待: 行動列がすべて一致。手番あたりの思考時間の中央値の差が 5% 以内。両方を PR に書く
- [ ] **Step 5: ROADMAP を直す** — Phase 5 の目標と M5.1〜M5.3 を、「助言出力（#33）」「助言サイドバーと会話（#34、#144）」「許可した手の実行（#35）」に書き換え、M5.4 として「方針を伝えて V4 の手を変える（#143）」を足す
- [ ] **Step 6: 全体を確かめる** — `cargo test`、`cargo clippy --all-targets --all-features -- -D warnings`、`cargo fmt --all -- --check`、`cargo test -p engine --release --test advisor_proposal -- --ignored`、`pnpm -C web test`、`pnpm -C web lint`、`pnpm -C web build` がすべて成功
- [ ] **Step 7: コミット** — `docs: 助言出力の計測手順と Phase 5 のロードマップを更新する (Refs #33)`

## 設計書との対応

| 設計書 10.1 の条件 | タスク |
|---|---|
| 4 つを WASM と MCP から使える | 10 |
| 提案の前後で盤面が変わらない | 5（構造は 2） |
| 提案を順に実行した手順が V4 と一致する | 5、8、9、10 |
| 敵 AI の手が一致する | 5（長い対局は `--ignored`） |
| 人間が動かした後の提案が合法 | 5 |
| すべての判断に日本語の説明 | 3 |
| 比較が戦闘ルールどおり、合法でない手に理由 | 4、7 |
| 古い版の実行を拒否 | 10 |
| 既存の AI の行動と思考時間が変わらない | 3、6、8、11 |
| 最初の提案の時間を計測 | 11 |
| 脅威の規則 | 6 |
| 「倒されそう」の的中率 | 11 |

詳しい理由（6.6 の後半）は PR 2、戦略（6.9）は PR 3 で扱う。この PR の `DecisionReason.detail_recorded` は常に `false` を返す。
