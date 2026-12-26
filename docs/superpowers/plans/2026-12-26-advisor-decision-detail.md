# 詳しい理由（#33 の PR 2）Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** V4 の提案に「なぜほかの手よりよいと判断したか」を付ける。選んだ手と次点を、V4 が実際に比べた値で並べて返す。

**Architecture:** V4 が手を選ぶ場所で、比べた値をその場で `decision_record` に渡す。記録するのは助言の提案（`capture` の中）だけで、ふだんの AI では何も作らない。どの判断も「比べた順に並んだ値の列」という 1 つの形（`Comparison`）にそろえ、助言側はそこから文と JSON を組み立てる。

**Tech Stack:** Rust 2024、bevy_ecs 0.15.4、serde / serde_json。

**Spec:** `docs/superpowers/specs/2026-12-25-llm-advisor-design.md`（6.6 の後半、10.2）

## 先に測った結果

2026-12-26 に、V4 対 V4（ヘックス、種 1、12 ターン、読み込めた 56 マップ）で、手を決めた判断と購入の経路を数えた。

| 判断 | 標準（47 マップ、34,359 手） | 小規模（9 マップ、3,144 手） |
|---|---|---|
| 通常の戦術・分隊の通常行動（再割り当てを含む） | 54.4% | 31.2% |
| 生産 | 16.5% | 23.1% |
| 間接部隊の射撃 | 1.4% | 9.2% |
| 占領計画・確定撃破・入線 | — | 23.6% |
| **詳しい理由の対象** | **約 72%** | **約 87%** |

- 小規模マップの分隊の手 980 のうち 88（9.0%）は、採点の後の規則で別の手に置き換わっていた。「上書きした規則を理由に返す」処理は、実際に使われる。
- 順位が 1 位でない部隊を先に動かす並べ替え（`execution_order`）は、この条件では 1 回も起きなかった。
- 購入の経路は 10 種類以上ある。

| 購入の経路 | 標準 | 小規模 | この計画での扱い |
|---|---|---|---|
| 部隊編成の探索（`rolling_plan`） | 44.7% | — | 編成案どうしの比較（Task 7） |
| 作戦の占領枠・輸送枠（`select_candidate_by`） | 21.5% | — | 施設 × 兵種の比較（Task 6） |
| 前線の編成（`front_force`） | 11.3% | — | 兵種の比較（Task 8） |
| 島の作戦（`plan_campaign_…`） | 10.7% | — | 施設 × 兵種の比較（Task 8） |
| 統合生産（`unified_production`） | 6.0% | 95.6% | 施設 × 兵種の比較（Task 6） |
| 補給輸送車、艦船の補充、隘路・撃ち合い・一本橋の専用の購入 | 5.8% | 4.4% | 決めた規則を返す（Task 8） |

## 決めたこと

1. **割り当ての次点は、同じ重みで解き直して求める。** 小規模マップの占領計画は、全歩兵の仕事を一度に割り当てる（ハンガリー法）ので、V4 は次点を持っていない。「その歩兵が別の仕事をする場合」と「その仕事を別の歩兵がする場合」の最良の割り当てを、V4 と同じ重みの行列と同じ解き方で求める。別の式は使わない。
2. **購入の記録は `World` でなく、助言の側に持つ。** 購入は手番の最初の 1 回でまとめて計画され、2 件目以降は列から出るだけである。`capture` が返した購入の記録を `Planner` が手番の間だけ持ち、発行された購入と照合する。生産の計画の型（`ProductionStepTrace`）は変えない。
3. **施設の入れ替えは照合のときに見つける。** 計画の最後に、着くまでの手番を縮めるため施設が入れ替わる。兵種だけが一致した場合は、「入れ替えた」ことを規則として返す。
4. **規則で決まる購入は、比較を作らずに規則を返す。** 補給輸送車のように、V4 が兵種を比べていない購入がこれに当たる。
5. **確定撃破の仕上げ（`SureKillFinish`）は規則を返す。** 比較は削り役を撃つ前に済んでいて、仕上げの時点では成立するかを確かめるだけである。

## Global Constraints

- V1〜V4、V100、V200 の行動を変えない。V4 の調整値、マップ名、座標による分岐を足さない。候補の選び方のコードは書き換えず、比べた値を横から記録する。
- `capture` の外では、記録用の値を作らない（クロージャで渡し、呼ばない）。
- 残すのは V4 が実際に比べた値だけ。説明のために別の式で計算し直した値を出さない。
- 比べる相手がなければ「ほかに候補なし」、対象外の判断は「詳しい理由の記録なし」と返す。
- 点数を勝率として扱わない。
- 部隊の ID は 10 進の文字列、手は `ProposedMove` の形で出力する。
- ソースコードに日本語のコメントを入れる。
- 各タスクの終わりに `cargo fmt --all -- --check`、`cargo clippy --all-targets --all-features -- -D warnings`、`cargo test -p engine --test ai_determinism --test ai_decision_contracts` を通す。
- コミットメッセージの末尾に `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>` を付ける。

## Review Focus

1. **同じ手番の 2 件目以降の購入**を聞く → 1 件目と同じように、その購入の比較が返る。Task 6 で確かめる。
2. **提案を断って自分で部隊を動かし、生産まで進めた**後に購入の理由を聞く → 立て直した後の計画の理由だけが返り、古い計画の理由が混ざらない。Task 6 で確かめる。
3. **動ける部隊が 1 つで、手も 1 つしかない** → panic せず「ほかに候補なし」と返る。Task 2 で確かめる。
4. **選んだ手と次点が同点** → 「差は 0」ではなく、同点であることと、同点のときの選び方が返る。Task 1 で確かめる。
5. **採点で選んだ手が、後から航空機の帰投・着陸・給油に差し替わった** → 差し替わる前の手の比較を付けない。Task 2 で確かめる。

## File Structure

| ファイル | 役割 |
|---|---|
| `engine/src/ai/comparison.rs`（新規） | 比較の記録の型と、「何が決め手か」の判定 |
| `engine/src/ai/decision_record.rs` | 比較と購入の記録を受け取り、`DecisionRecord` に入れる |
| `engine/src/advisor/detail.rs`（新規） | 比較の記録から、詳しい理由の JSON と文を作る |
| `engine/src/advisor/reason.rs`、`proposal.rs` | 詳しい理由を理由に付ける。購入の記録を手番の間だけ持つ |
| `engine/src/ai/tactics/scoring.rs`、`v2.rs`、`small_map.rs`、`small_map/key_terrain.rs`、`small_map/squad_executor.rs` | 採点の内訳と、上書きした規則を残す |
| `engine/src/ai/v4/capture_completion.rs`、`capture_completion/indirect_value.rs`、`capture_completion/sure_kill.rs` | 射撃・撃破・占領の割り当ての比較を残す |
| `engine/src/ai/v4/candidate.rs`、`unified_production/`、`rolling_plan.rs`、`production_pipeline/`、`production.rs`、`maritime/`、`artillery_duel/`、`airport_slots.rs` | 購入の比較と規則を残す |
| `engine/tests/advisor_detail.rs`（新規） | 実際の対局で、比較の 1 位と実際の手が一致することと、付いた割合 |

---

### Task 1: 比較の型と、詳しい理由の出力

**Files:**
- Create: `engine/src/ai/comparison.rs`, `engine/src/advisor/detail.rs`
- Modify: `engine/src/ai/mod.rs`、`engine/src/ai/decision_record.rs`、`engine/src/advisor/mod.rs`、`engine/src/advisor/reason.rs`、`engine/tests/advisor_proposal.rs:317`（`detail_recorded` が常に false という確認を消す）
- Test: 上の新規 2 ファイルの `tests`

**Interfaces:**
- Produces:
  ```rust
  // ai/comparison.rs
  pub(crate) enum Better { Higher, Lower }
  pub(crate) struct Key { pub name: &'static str, pub value: f64, pub better: Better, pub text: Option<&'static str> } // text: 優先度のように言葉で示す値
  impl Key { pub(crate) fn higher(name: &'static str, value: impl Into<f64>) -> Self; pub(crate) fn lower(..) -> Self; pub(crate) fn with_text(self, text: &'static str) -> Self; }
  pub(crate) struct Part { pub name: &'static str, pub value: i32 }        // 総合点の内訳
  pub(crate) enum Subject { Unit(Entity, AiCommand), Purchase(GridPosition, UnitType), NoPurchase(GridPosition) }
  pub(crate) struct Choice { pub subject: Subject, pub follow_up: Option<(Entity, AiCommand)>, pub keys: Vec<Key>, pub parts: Vec<Part> }
  pub(crate) enum Relation { SameUnit, OtherUnit, OtherType, OtherSite, WithoutIt }
  pub(crate) struct Need { pub role: &'static str, pub missing: u32 }
  pub(crate) struct Comparison {
      pub first: Choice,                       // V4 の比較で 1 位の手。rule がなければ、選んだ手
      pub others: Vec<(Relation, Choice)>,
      pub tie: &'static str,                   // すべて同じ値のときの選び方
      pub rule: Option<&'static str>,          // 後段の規則が決めた場合の、その規則
      pub need: Option<Need>,
  }
  pub(crate) enum Verdict { OnlyOption, Key { key: usize, other: usize }, Tie, Rule(&'static str) }
  impl Comparison {
      pub(crate) fn ruled(subject: Subject, rule: &'static str) -> Self;  // 比べずに規則で決めた手
      pub(crate) fn verdict(&self) -> Verdict;
  }
  /// 選定の途中で候補を控える。記録中でなければ何もしない。
  pub(crate) struct Rivals(Option<Vec<Choice>>);
  impl Rivals {
      pub(crate) fn begin() -> Self;
      pub(crate) fn offer(&mut self, choice: impl FnOnce() -> Choice);
      /// 選んだ購入を 1 位にし、別の兵種の最良と、同じ兵種で別の施設の最良を次点にする
      pub(crate) fn purchase(self, site: GridPosition, unit_type: UnitType, tie: &'static str, need: Option<Need>) -> Option<Comparison>;
  }

  // ai/decision_record.rs
  impl DecisionLayer { pub(crate) fn keeps_comparison(self) -> bool; }  // 下の 10 種だけ true
  pub(crate) fn recording() -> bool;                                    // #[cfg(test)] を外す
  pub(crate) fn note_comparison(entity: Entity, comparison: impl FnOnce() -> Comparison);
  pub(crate) fn note_purchase(comparison: impl FnOnce() -> Option<Comparison>);
  pub(crate) struct DecisionRecord { pub layer, pub tactics, pub comparison: Option<Comparison>, pub purchases: Vec<Comparison> }

  // advisor/detail.rs
  #[derive(Clone, PartialEq, Debug, Serialize)]
  pub struct DetailReason { pub options: Vec<ComparedOption>, pub decided_by: DecidedBy, pub need: Option<NeedReason> }
  pub struct ComparedOption { pub relation: &'static str, pub label: String, pub mv: Option<ProposedMove>, pub follow_up: Option<String>, pub keys: Vec<ComparedKey>, pub parts: Vec<ScorePart> } // mv は JSON で "move"
  pub struct ComparedKey { pub name: &'static str, pub value: f64, pub better: &'static str, pub text: Option<&'static str> }
  pub struct ScorePart { pub name: &'static str, pub value: i32 }   // 0 の項目は出さない
  pub struct NeedReason { pub role: &'static str, pub missing: u32 }
  #[serde(tag = "kind", rename_all = "snake_case")]
  pub enum DecidedBy { OnlyOption, Key { name: &'static str, chosen: f64, runner_up: f64 }, Tie { rule: &'static str }, Rule { rule: &'static str } }
  pub(super) fn describe(world: &World, comparison: &Comparison) -> DetailReason;
  impl DetailReason { pub(super) fn sentence(&self) -> String; }

  // advisor/reason.rs — DecisionReason に足す
  pub detail: Option<DetailReason>, pub detail_summary: String   // detail_recorded は detail.is_some()
  ```

`keeps_comparison` が true の層: `Tactics`、`Reassigned`、`SquadAction`、`IndirectFirst`、`Softening`、`SureKill`、`SureKillFinish`、`CapturePlan`、`LineEntry`、`Production`。

決まり:
- `verdict` は、`rule` → 候補なし → 値の順に見る。値は、次点ごとに「初めて違う `Key`」を求め、その位置が最も後ろのもの（最も競った次点）を選ぶ。全部同じ次点があれば `Tie`。
- `note_comparison` は部隊ごとに控える。`capture` は、手を決めた部隊のもので、層が `keeps_comparison` のときだけ返す。`note_replacement` と `discard` は、`tactics` と一緒に比較も捨てる。
- `f64` の JSON は、整数なら整数で出す（`120.0` でなく `120`）。
- `ComparedOption.relation` は、1 番目が `"first"`、次点は `Relation` の snake_case（`"same_unit"` など）。
- `detail_summary` の文: 記録なし「詳しい理由の記録なし」、候補なし「ほかに候補なし」、総合点「次点との総合点の差は {差} です」、ほかの値「{名前}が決め手です（{選んだ手の値}、次点は {次点の値}）」（`text` があれば値の代わりに使う）、同点「次点と同じ評価です。{tie}」、規則「{rule}」。どれも末尾に「。」は付けない。

- [ ] **Step 1: 失敗するテストを書く**
  ```rust
  // ai/comparison.rs
  #[test] fn the_first_differing_key_decides() { /* [優先度 5, 点 10] 対 [優先度 5, 点 7] → Key { key: 1, other: 0 } */ }
  #[test] fn the_closest_rival_is_reported() { /* 次点 A は優先度で、B は点で負ける → other は B */ }
  #[test] fn lower_is_better_when_the_key_says_so() { /* 到着 2 手番 対 3 手番（Lower）→ Key { key: 0, .. } */ }
  #[test] fn equal_keys_are_a_tie_and_no_rivals_is_the_only_option() { /* Tie / OnlyOption */ }
  #[test] fn a_rule_wins_over_the_comparison() { assert!(matches!(c.verdict(), Verdict::Rule("規則"))); }
  #[test] fn rivals_keep_the_best_other_type_and_the_best_other_site() { /* capture の中。歩兵@A(2)、歩兵@B(3)、戦車@A(4)、戦車@B(5)（Lower）で歩兵@A を選ぶ → OtherType は 戦車@A、OtherSite は 歩兵@B */ }
  #[test] fn nothing_is_kept_outside_capture() { /* offer のクロージャが呼ばれず、purchase が None */ }

  // advisor/detail.rs
  #[test] fn sentences_state_what_decided_the_move() {
      // 総合点 9120 対 9000 →「次点との総合点の差は 120 です」、同点 →「次点と同じ評価です。先に調べた手を選びます」、候補なし →「ほかに候補なし」
  }
  #[test] fn whole_numbers_are_written_without_a_fraction() { assert_eq!(serde_json::to_value(&key).unwrap()["value"], json!(120)); }

  // ai/decision_record.rs
  #[test] fn only_comparing_layers_return_a_comparison() { /* 同じ部隊に note_comparison し、層が Naval なら None、Tactics なら Some */ }
  #[test] fn a_replaced_move_loses_its_comparison() { /* note_replacement の後は None */ }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --lib -- comparison detail decision_record`。期待: コンパイルエラー
- [ ] **Step 3: 実装する** — `reason.rs` の `explain` は、`record.comparison` があれば `detail::describe` で `detail` を作る。`detail_recorded` は `detail.is_some()`
- [ ] **Step 4: 通ることを確かめる** — 同じコマンドと `cargo test -p engine --test advisor_proposal --test advisor_candidates` が成功
- [ ] **Step 5: コミット** — `feat(advisor): 比べた手の記録と、詳しい理由の出力の形を追加する (Refs #33)`

---

### Task 2: 標準マップの通常の戦術

**Files:**
- Modify: `engine/src/ai/tactics/scoring.rs`、`engine/src/ai/tactics/v2.rs`、`engine/src/ai/wait_probe.rs`（`ScoreParts`）、`engine/src/ai/decision_record.rs`（`keeps_runners_up`）
- Test: `engine/tests/advisor_detail.rs`、`engine/src/ai/tactics/v2/detail_tests.rs`（新規）

**Interfaces:**
- Consumes: Task 1
- Produces:
  ```rust
  // tactics/scoring.rs
  impl BestAction {
      pub(crate) fn offer(&mut self, rank: Rank, command: impl FnOnce() -> AiCommand);                 // 今のまま。内訳なし
      pub(crate) fn offer_with(&mut self, rank: Rank, command: impl FnOnce() -> AiCommand, parts: impl FnOnce() -> Vec<Part>);
  }
  pub(crate) struct RankedCommand { pub entity, pub rank, pub command, pub parts: Vec<Part> }
  pub(crate) fn rank_keys(rank: Rank) -> Vec<Key>;                       // [優先度（説明つき）, 総合点]
  impl BestUnitAction { pub(crate) fn comparison(&self) -> Option<Comparison>; }
  // wait_probe.rs — ScoreParts に足す
  pub corridor: i32, pub blockade_site: i32
  impl ScoreParts { pub(crate) fn parts(&self, action: Part) -> Vec<Part>; }
  // tests/advisor_detail.rs
  fn check(map: &str, turns: u32) -> Coverage;                           // 全提案を下の不変条件で調べ、層ごとの件数を返す
  impl Coverage { fn total(&self, layer: &str) -> usize; fn with_detail(&self, layer: &str) -> usize; fn rules(&self) -> usize; fn seen_relation(&self, relation: &str) -> bool; }
  ```

内訳の名前: 地形 / 位置取り / 部隊の目標への接近 / 単独行動での接近 / 輸送役が工場へ戻る価値 / 海岸への接近 / 拠点・敵への接近 / 道や橋をふさぐ減点 / 敵の生産拠点をふさぐ価値 / 行動の加点。行動の加点は `score − 移動先の点` とし、占領・攻撃・待機の回復・合流をまとめる。

決まり:
- `keeps_runners_up()` は、`with_runners_up` の中か、記録中なら true。
- `ScoreParts` を作る条件（`detailed`）に `keeps_runners_up()` を足す。
- 次点は、同じ部隊の 2 番目（`SameUnit`）と、別の部隊の最良（`OtherUnit`）。同点の選び方は「先に調べた手を選びます」。
- `decide_action_ranked` で、`note_tactics_choice` と同じ所から `note_comparison` を呼ぶ。

- [ ] **Step 1: 失敗するテストを書く**

  `advisor_detail.rs` の `check` は、`play` で毎手 `propose` し、次を確かめる。
  ```rust
  assert_eq!(reason.detail_recorded, reason.detail.is_some());
  assert_eq!(reason.detail_summary == "詳しい理由の記録なし", !reason.detail_recorded);
  // 規則で決まった手でなければ、比較の 1 位が提案と同じ手
  if !matches!(detail.decided_by, DecidedBy::Rule { .. }) { assert_eq!(detail.options[0].mv.as_ref(), Some(&proposal.mv)); }
  // 1 位は、どの次点にも負けていない（keys を順に better の向きで比べる）
  // 総合点の内訳があれば、合計が総合点と一致する
  assert_eq!(option.parts.iter().map(|p| i64::from(p.value)).sum::<i64>(), total_score);
  // 次点の手は validate を通るか、同じ部隊か別の部隊のもの（重複なし）
  ```
  ```rust
  #[test] fn standard_tactics_compare_the_same_unit_and_another_unit() {
      let c = check("map_6", 3);
      assert_eq!(c.with_detail("tactics"), c.total("tactics"));            // 通常の戦術は全部に付く
      assert!(c.seen_relation("same_unit") && c.seen_relation("other_unit"));
  }
  // tactics/v2/detail_tests.rs
  #[test] fn a_lone_unit_with_one_tile_has_no_other_option() { /* 四方を海に囲まれた歩兵 1、敵は届かない所 → Verdict::OnlyOption */ }
  #[test] fn a_landing_replacement_drops_the_comparison() { /* air_return/tests.rs の着陸の盤面を capture で包む → layer が LandingInstead、comparison が None */ }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --test advisor_detail`。期待: `with_detail("tactics")` が 0 で失敗
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test -p engine --test advisor_detail --test advisor_candidates` と `cargo test -p engine --lib tactics` が成功
- [ ] **Step 5: コミット** — `feat(advisor): 標準マップの戦術が比べた手と点数の内訳を返す (Refs #33)`

---

### Task 3: 小規模マップの分隊の通常行動

**Files:**
- Modify: `engine/src/ai/tactics/scoring.rs`（`BestAction::replace`）、`engine/src/ai/tactics/small_map.rs`、`small_map/key_terrain.rs`、`small_map/squad_executor.rs`、`small_map/execution_order.rs`
- Test: `engine/tests/advisor_detail.rs`、`small_map/squad_executor.rs` の `tests`

**Interfaces:**
- Produces:
  ```rust
  /// 採点の後で、選んだ手を置き換える規則。
  pub(crate) enum OverrideRule { SafeAdvance, StayBehindFront, PlugEntry, StrikeFromSafestTile, SafeApproach, AirDetour, FuelReturn, FireInPlace, FireFirst, ReadyFirst }
  impl OverrideRule { pub(crate) const ALL: [Self; 10]; pub(crate) fn description(self) -> &'static str; }
  impl BestAction { pub(crate) fn replace(&mut self, rank: Rank, command: AiCommand, rule: OverrideRule); pub(crate) fn rule(&self) -> Option<OverrideRule>; }
  ```

| 規則 | 場所 | 説明 |
|---|---|---|
| `SafeAdvance` | `safe_advance` の 1 つ目 | 次の敵の手番に倒されない範囲で、前のマスへ出ます |
| `StayBehindFront` | `safe_advance` の 2 つ目 | 前に出ると倒されるので、守る線の内側にとどまります |
| `PlugEntry` | `plug_entry_tile` | 敵が自軍の拠点の隣へ入れないように、マスをふさぎます |
| `StrikeFromSafestTile` | `air_strike_approach_tile` の攻撃 | 受ける損害が最も小さいマスから、目標を攻撃します |
| `SafeApproach` | 同、待機の 1 つ目 | 次の手番に目標を撃てるマスのうち、受ける損害が最も小さい所で待ちます |
| `AirDetour` | 同、待機の 2 つ目 | 敵の射程を避けて、回り道で目標に近づきます |
| `FuelReturn` | `evaluate_unit` の帰投 | 燃料が切れる前に、空港へ戻ります |
| `FireInPlace` | `prefer_fire_in_place`（V4 では使わない） | 動くと撃てなくなるので、その場で撃ちます |
| `FireFirst` | `execution_order::select` が別の部隊を返したとき | 前の部隊が動く前に、間接部隊の射撃を済ませます |
| `ReadyFirst` | 順位 1 位でない部隊から始めたとき | 先に動ける部隊から動かします |

内訳の名前: 占領は「占領の加点」「前線の都市」。攻撃は「与える損害」「受ける反撃」「攻撃の後に受ける損害」「味方と一緒に倒せる敵」「地形」「生産施設をふさぐ減点」。待機は「地形」「都市から撃てる位置」「目標までの手番」「目標までの距離」「敵の射程に入る危険」。合流は「合流の価値」。

決まり:
- 規則が置き換えた手の比較は、置き換える前の 1 位（`top[0]`）を `first` に、規則の説明を `rule` に入れる。次点は残す。
- `FuelReturn` は候補を比べずに決めるので、`Comparison::ruled` にする。今の `best.offer((Normal, 0), …)` と同じ手と順位になるように、`replace` で置く。
- 同点の選び方は「敵の首都に近い部隊から動かします」。
- `choose_ranked` で `note_comparison` を呼ぶ。`EvaluatedAction` に `rule: Option<OverrideRule>` を足す。

- [ ] **Step 1: 失敗するテストを書く**
  ```rust
  // advisor_detail.rs
  #[test] fn small_map_squads_compare_their_moves() {
      let c = check("map_1", 6);
      assert_eq!(c.with_detail("squad_action"), c.total("squad_action"));
      assert!(c.rules() > 0, "上書きされた手が 1 つもない");
  }
  // squad_executor.rs の tests — 既存の setup_cooperative_fire_world を使う
  #[test] fn a_gun_that_fires_first_reports_the_rule() { /* capture の比較が rule == Some(FireFirst.description())、first は前衛の手 */ }
  #[test] fn every_override_rule_has_a_description() { /* ALL を走査 */ }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --test advisor_detail small_map`。期待: `with_detail` が 0 で失敗
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — 同じコマンドと `cargo test -p engine --lib small_map` が成功
- [ ] **Step 5: コミット** — `feat(advisor): 小規模マップの分隊が比べた手と、上書きした規則を返す (Refs #33)`

---

### Task 4: 間接部隊の射撃

**Files:**
- Modify: `engine/src/ai/v4/capture_completion/indirect_value.rs`、`engine/src/ai/v4/capture_completion.rs`（`decide_indirect_shot`、`decide_softening_shot`）
- Test: `indirect_value.rs` の `tests`、`engine/tests/advisor_detail.rs`

**Interfaces:**
- Produces:
  ```rust
  /// 1 発の価値の内訳（G）。value = dealt + after − before（負なら 0）
  struct Worth { dealt: u64, before: u64, after: u64 }
  struct Shot<'a> { rank: (bool, u64), worth: Worth, shooter: &'a UnitView, foe: &'a UnitView }   // 今の組を置き換える
  ```

比べる値の順: 「撃った後に倒しきれるか」（`KillsFirst` のときだけ。1 / 0）→「1 発の価値」→「ほかの敵を撃った場合の価値」（小さい方）→「この敵を撃てるほかの部隊の数」（小さい方）。
内訳: 「削る価値」= dealt、「後の直接攻撃の得（撃った場合）」= after、「後の直接攻撃の得（撃たない場合）」= −before。値が 0 で打ち切られた射撃は候補に入らないので、合計は「1 発の価値」と一致する。
次点は、同じ撃ち手の別の標的と、別の撃ち手の最良。同点の選び方は「位置の順に選びます」。

決まり:
- `vacate_for_production_if_needed` が移動に替えた手は、射撃の比較を残し、規則「この射撃より、施設を空けて部隊を作る方が価値があります」を入れる。
- `decide_softening_shot` の直接攻撃の削りは、「倒す敵の価値」（価格 × HP）の比較にする。

- [ ] **Step 1: 失敗するテストを書く**
  ```rust
  // indirect_value.rs — 既存のテストの盤面（撃ち手 1、標的 2）を使う
  #[test] fn the_recorded_shot_keeps_its_worth_and_the_other_target() { /* capture の比較: first の標的が best_shot と同じ、SameUnit の次点がもう 1 つの標的、内訳の合計 == 1 発の価値 */ }
  #[test] fn leaving_the_factory_is_reported_as_a_rule() { /* 既存の vacate の盤面 → rule が Some、first は Attack */ }
  // advisor_detail.rs
  #[test] fn indirect_shots_compare_targets() { /* map_1 6 ターンの "softening" と map_6 8 ターンの "indirect_first" が、どちらも 1 件以上で、全部に付く */ }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --lib indirect_value`。期待: 失敗
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — 上のテストと `cargo test -p engine --lib capture_completion` が成功
- [ ] **Step 5: コミット** — `feat(advisor): 間接部隊の射撃が比べた標的と価値の内訳を返す (Refs #33)`

---

### Task 5: 占領計画と確定撃破

**Files:**
- Modify: `engine/src/ai/v4/capture_completion.rs`（`decide`）、`capture_completion/sure_kill.rs`
- Test: 上の 2 ファイルの `tests`、`engine/tests/advisor_detail.rs`

**Interfaces:**
- Produces:
  ```rust
  // capture_completion.rs
  /// 組 (歩兵, 仕事) を固定したときの、重みの合計が最大の割り当て。固定できなければ None
  fn best_assignment_with(weights: &[Vec<u64>], fixed: (usize, usize)) -> Option<Vec<(usize, usize)>>;
  /// 割り当て全体を、重みの段の順に並べた値にする
  fn assignment_keys(..) -> Vec<Key>;
  ```

**占領計画**（`CapturePlan`、`LineEntry`）。比べるのは割り当て全体で、値の順は重みの段と同じにする:
「この手番に終える占領」（件数）→「敵の生産拠点で始める占領」（Σ(8 − 手番数)）→「始める占領」（同）→「守る線に入る歩兵」（人数）→「場所の入れ替え」（小さい方）→「近さと危険度」（段の下の桁の合計）。
次点は、同じ歩兵が別の仕事をする最良の割り当て（`SameUnit`）と、同じ仕事を別の歩兵がする最良の割り当て（`OtherUnit`）。どちらも `best_assignment_with` を候補の数だけ呼び、重みの合計が最大のものを取る。表示する手は、`SameUnit` ならその歩兵の仕事、`OtherUnit` ならその仕事をする歩兵の手（`command_for`）。同点の選び方は「割り当ての計算で先に見つかった組を選びます」。

規則になる手:
- 入れ替えの退去 → 比較は入れ替えが要る組のもの。規則「この拠点の占領を終えられる歩兵に、場所をゆずります」
- 保持役の交代（`line_relief`）→ `Comparison::ruled`。「弱った部隊を合流させ、元気な歩兵に守りを替わります」

**確定撃破**（`SureKill`）。値の順は `Plan` の順位と同じにする:
「その部隊が単独で倒せる敵の数」（小さい方）→「倒す敵の価値」→「使う部隊の費用」（小さい方）→「敵の生産拠点の上に立つ数」→「ほかの撃破と取り合う数」（小さい方）→「攻撃するマスの防御」。
2 体の組は `follow_up` に仕上げ役の手を入れる。次点は、同じ部隊で始める別の案と、別の部隊で始める案。同点の選び方は「位置の順に選びます」。

`SureKillFinish` は `Comparison::ruled`、「組にした部隊が削った敵を、続けて倒しきります」。

- [ ] **Step 1: 失敗するテストを書く**
  ```rust
  // capture_completion.rs
  #[test] fn fixing_the_chosen_pair_gives_the_best_total() { /* 3×3 の重み。固定なしの最適の組を固定した合計が、ほかのどの組を固定した合計以上 */ }
  #[test] fn assignment_keys_order_like_the_weights() { /* 乱数でない 4×5 の重みの全割り当てを列挙し、keys の順と重みの合計の順が一致 */ }
  #[test] fn the_capture_plan_reports_another_job_and_another_unit() { /* 歩兵 2、拠点 2 → SameUnit と OtherUnit の両方がある */ }
  // sure_kill.rs — 既存の fixture を使う
  #[test] fn the_kill_compares_the_units_that_could_do_it() { /* 倒せる部隊が 2 つ → first は decide の手、OtherUnit がもう 1 つ、決め手は「その部隊が単独で倒せる敵の数」 */ }
  #[test] fn a_pair_names_the_finisher() { /* 2 体の組 → follow_up が仕上げ役の攻撃 */ }
  // advisor_detail.rs
  #[test] fn capture_plans_and_kills_compare_assignments() { /* map_1 8 ターンと map_2 8 ターンで capture_plan・sure_kill・sure_kill_finish が各 1 件以上、全部に付く */ }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --lib capture_completion`。期待: コンパイルエラー
- [ ] **Step 3: 実装する** — 割り当ての解き直しは `recording()` のときだけ行う
- [ ] **Step 4: 通ることを確かめる** — 上のテストが成功
- [ ] **Step 5: コミット** — `feat(advisor): 占領計画と確定撃破が比べた割り当てを返す (Refs #33)`

---

### Task 6: 購入の記録と、施設 × 兵種の比較

**Files:**
- Modify: `engine/src/advisor/proposal.rs`、`reason.rs`、`engine/src/ai/v4/candidate.rs`（`select_candidate_by`）、`production_pipeline/slot_allocation.rs`、`unified_production/scoring.rs`、`unified_production/balanced.rs`
- Test: `engine/tests/advisor_detail.rs`、`unified_production` の既存テストのファイル

**Interfaces:**
- Produces:
  ```rust
  // advisor/proposal.rs — Planner に足す
  purchases: Vec<Comparison>          // 今の手番の計画が比べた購入。計画を立て直すと空にする
  fn purchase_comparison(&self, site: Cell, unit_type: UnitType) -> Option<Comparison>;
  // unified_production/scoring.rs — PurchaseOrder に足す（書き忘れをコンパイルエラーにする）
  why: Option<Comparison>
  ```

決まり:
- `think` は、手にならなかった試行も含めて、`record.purchases` を `purchases` へ足す。手番が変わったときと `replan_from_current_board` を呼んだときに空にする。
- 照合は、施設と兵種が一致する最後の記録 → 兵種だけが一致する最後の記録、の順。後者は `rule` を「早く着くように、作る施設を入れ替えました」にする。
- 計画の比較が付いた購入には、従来の `ProductionReason`（作戦と役割）もそのまま付ける。

比べる値:

| 選び方 | 値の順 | 不足（`Need`） |
|---|---|---|
| 作戦の枠（`select_candidate_by`） | 1 枠の予算に収まる（1 / 0）→ 費用あたりの働き → 費用（小） | 枠の名前と、残りの数 |
| 統合生産: 占領 | 自軍の首都の近くの拠点か（1 / 0）→ 占領を終えるまでの手番（小）→ 同じ手番で着ける施設の数（小）→ 拠点の収入 → 費用（小）→ 施設と拠点の距離（大） | 「占領」、残りの枠 |
| 統合生産: 空輸 | ほかの方法で届かない拠点か（1 / 0）→ 早まる手番 → 拠点の収入 → 着くまでの手番（小） | 「空輸」、要る数 − 今の数 |
| 統合生産: 最低限の歩兵・残りの歩兵 | 費用（小） | 「歩兵」、目標 − 今の数（残りの歩兵は不足なし） |
| 統合生産: 対空 | 射程 → 費用（小） | 「対空」、目標 − 今の数 |
| 統合生産: 対地の航空機 | 敵の砲へのダメージの合計 → 費用（小） | 「敵の砲を倒す航空機」 |
| 統合生産: 対歩兵の間接部隊 | 費用あたりのダメージ → ダメージの合計 → 費用（小） | 「歩兵を撃つ間接部隊」 |
| 統合生産: 対装甲の間接部隊 | 射程 → 戦車へのダメージ → 費用（小） | 「戦車を撃つ間接部隊」 |
| 統合生産: 前線の車両 | 戦車へのダメージ → 費用（大）、または 移動力 → 費用（小） | 不足なし |

統合生産のうち、陸路で敵に届かない盤面だけで使う 3 つの段（`allocate_legacy_combat_phases` の対空・間接・直接）は、`Comparison::ruled`「陸路で敵に届かないので、対空・間接・直接の順に足りない部隊を買います」にする。一本橋の盤面は Task 8 で扱う。

- [ ] **Step 1: 失敗するテストを書く**
  ```rust
  // advisor_detail.rs
  #[test] fn small_map_purchases_compare_types_and_sites() { /* map_1 と map_2 の 8 ターン。"production" の全部に付き、other_type と need がどちらも 1 件以上 */ }
  #[test] fn the_second_purchase_of_a_turn_keeps_its_reason() { /* map_1 の 1 ターン目。続けて実行した 2 件の購入の両方に detail がある */ }
  #[test] fn a_rebuilt_plan_does_not_reuse_old_purchases() {
      // map_1 の 3 ターン目。1 件目の購入を断り、同じ施設で別の兵種を自分で買う
      // → 次の提案の detail の options[0] が、その提案の施設と兵種に一致する（rule のときは除く）
  }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --test advisor_detail purchase`。期待: 失敗
- [ ] **Step 3: 実装する** — 選定のループでは、候補を今の最良と比べる所の直前で `Rivals::offer` を呼ぶ。`balanced.rs` の兵種選びは、`filter` した候補を `Rivals` に渡してから、今の `max_by_key` で選ぶ
- [ ] **Step 4: 通ることを確かめる** — 同じコマンドと `cargo test -p engine --lib -- unified_production candidate` が成功
- [ ] **Step 5: コミット** — `feat(advisor): 購入が比べた兵種・施設と、埋める不足を返す (Refs #33)`

---

### Task 7: 部隊編成の探索による購入

**Files:**
- Modify: `engine/src/ai/v4/rolling_plan.rs`（`plan_force_package_with_catalog`、`ForcePackagePlan`）、`production_pipeline/slot_allocation.rs`、`ForcePackagePlan` を直接組み立てている所（`island_campaign_analysis.rs` のテスト、`plan_revision` のテスト、`rolling_plan/` の 2 か所）に空の値を足す
- Test: `engine/src/ai/v4/rolling_plan/tests.rs`、`engine/tests/advisor_detail.rs`

**Interfaces:**
- Produces:
  ```rust
  // ForcePackagePlan に足す
  /// この手番の購入ごとの、その購入を含まない最良の案との比較。記録中だけ入る
  pub why: Vec<(PlannedPurchase, Comparison)>,

  /// 選び方ごとに、「(施設, 兵種) をこの手番に買わない案」の最良を持つ。記録中だけ作る
  struct RunnerUps { without: HashMap<(GridPosition, UnitType), (PlanScore, SearchState)>, worst: Option<Vec<Key>> }
  fn package_keys(selection: Selection, score: PlanScore, delay_cost_per_turn: u32) -> Vec<Key>;
  enum Selection { WithinDeadline, Hold, CheapestHold, Feasible, BestEffort }
  ```

値の順（今の 4 つの `update_…_score_lazy` の順と同じ）:

| 選び方 | 値の順（すべて小さい方） |
|---|---|
| `Feasible`、`WithinDeadline` | 費用・損害・遅れの合計 → 終わるまでの手番 → 費用 |
| `Hold`、`BestEffort` | 残る敵の HP → 受ける損害の見込み → 最初の攻撃までの手番 → 費用 |
| `CheapestHold` | 費用と損害の合計 → 費用 → 残る敵の HP |

`None`（`u32::MAX`）は `text` で示す。攻撃は「攻撃できない」、完了は「終わらない」。

決まり:
- 次点は `Relation::WithoutIt`。表示する手は、その案が同じ施設でこの手番に買う兵種、買わなければ `NoPurchase`（表記は「(x,y) では買わない」）。
- `RunnerUps` は候補を採点するたびに更新する。候補の値が、持っている最良のうち最も悪いもの以上なら飛ばす。
- 探索の後で足した購入（`fill_best_effort_current_screen`）は規則「空いている施設で、前線の部隊を足します」、前倒しした購入（`left_shift_purchases`）は規則「後で買う予定の部隊を、資金が足りるので早めます」。
- `choose_rolling_plan` が前の計画を続けた（選ばれた案の `why` が空）ときは、購入ごとに規則「前の手番に立てた編成の計画の続きです」を入れる。
- `record_slot_order` で、`planned_purchase` に対応する `why` を `note_purchase` に渡す。

- [ ] **Step 1: 失敗するテストを書く**
  ```rust
  // rolling_plan/tests.rs — 既存の input() を使う
  #[test] fn each_current_purchase_is_compared_with_the_best_plan_without_it() {
      // capture の中で plan_force_package。why が current_purchases と同じ数。
      // 小さい input では、全候補を直接評価した「含まない最良」と一致する
  }
  #[test] fn recording_does_not_change_the_plan() { assert_eq!(plan.purchases, recorded.purchases); }
  #[test] fn nothing_is_kept_when_not_recording() { assert!(plan.why.is_empty()); }
  // advisor_detail.rs
  #[test] fn standard_purchases_compare_force_packages() { /* map_6 4 ターン。without_it が 1 件以上 */ }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --lib rolling_plan`。期待: コンパイルエラー
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — 上のテストが成功
- [ ] **Step 5: コミット** — `feat(advisor): 部隊編成の購入を、買わない場合の最良の案と比べて返す (Refs #33)`

---

### Task 8: 残りの購入の経路

**Files:**
- Modify: `engine/src/ai/v4/production_pipeline/front_force.rs`、`artillery_carriers.rs`、`engine/src/ai/production.rs`（`plan_campaign_shortfall_production_with_damage`）、`engine/src/ai/v4/maritime/production.rs`、`maritime/foot_pass_roles.rs`、`artillery_duel/purchase.rs`、`unified_production/scoring.rs`（一本橋）、`airport_slots.rs`
- Test: `engine/tests/advisor_detail.rs`

比較を残す経路:

| 経路 | 値の順 | 不足 |
|---|---|---|
| 島の作戦 | 占領を終えるまでの手番（小）→ 攻撃できる敵の兵種の数 → ダメージの合計 → 費用（小） | 重い輸送 / 軽い輸送 / 占領 / 戦闘 と残りの数 |
| 前線の編成: 砲台（`pick_gun`） | 費用あたりのダメージ → 費用（小） | 「前線を撃つ砲台」1 |
| 前線の編成: 中心の部隊（`pick_core_direct`） | 着くまでの手番（小）→ 受けるダメージ（小）→ 与えるダメージ → 費用（小） | — |
| 前線の編成: 補充（`pick_fillers`） | 費用（小） | — |
| 空港の枠が足りないとき（`stronger_aircraft`） | 1 発で与える損害 → 敵の残り HP を考えない損害 → 費用（小） | — |

規則を返す経路:

| 経路 | 規則 |
|---|---|
| 補給輸送車（`allocate_artillery_carriers`） | 砲台を運ぶ補給輸送車が足りないので買います |
| 機動部隊の量産（`allocate_mobile_force`） | 間接部隊・歩兵・装甲車を、決まった順に買います |
| 艦船・航空機の補充（`decide_supplementary_production`） | 余った資金で、海を渡る輸送と、海と空の戦力を補います |
| 隘路の盤面（`foot_pass_roles::next_purchase`） | 歩兵と装甲車しか渡れない道を攻めるため、足りない役割の部隊を買います |
| 撃ち合いの盤面（`artillery_duel::next_purchase`） | 対岸と撃ち合うため、補給輸送車・間接部隊・占領役の順に足りない部隊を買います |
| 一本橋の盤面（`SingleBridgeFront::decide_purchases`） | 橋を突破するため、占領役・間接部隊・戦車を決まった順にそろえます |

- [ ] **Step 1: 失敗するテストを書く**
  ```rust
  #[test] fn every_purchase_has_a_detail_on_every_kind_of_map() {
      // map_6 と map_20（標準）、map_3（島）、map_5（一本橋）、map_29（撃ち合い）、map_37（隘路）、各 6 ターン
      assert_eq!(c.with_detail("production"), c.total("production"), "{map}");
  }
  ```
- [ ] **Step 2: 失敗を確かめる** — `cargo test -p engine --test advisor_detail every_purchase`。期待: map_3 か map_29 で失敗
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — 同じコマンドと `cargo test -p engine --lib` が成功
- [ ] **Step 5: コミット** — `feat(advisor): 島の作戦・前線の編成・専用の購入の理由を返す (Refs #33)`

---

### Task 9: 計測と仕上げ

**Files:**
- Modify: `engine/tests/advisor_detail.rs`、`mcp-server/src/main.rs`（`advisor_tools_work_after_opt_in` で `detail` を確かめる）、`docs/superpowers/specs/2026-12-25-llm-advisor-design.md`、`docs/07-project-management/ROADMAP.md`

- [ ] **Step 1: 割合を測るテストを書く** — `#[ignore] detail_coverage`。標準（map_3・map_6・map_20）と小規模（map_1・map_2・map_42）を種 1 と 2、12 ターンで動かし、`check` の不変条件を全手で確かめながら、層ごとの「付いた手 / 全部の手」「規則で決まった割合」「同点の割合」を表にする。
  ```rust
  assert!(standard >= 0.65 && small >= 0.80);   // 先の計測の見込みは 0.72 と 0.87
  ```
- [ ] **Step 2: 実行する** — `cargo test -p engine --release --test advisor_detail -- --ignored --nocapture`。値を PR に書く。下限を割ったら、下限を下げずに原因を調べる
- [ ] **Step 3: 通常の AI が変わらないことを確かめる** — `main` とこのブランチの `mcp-server` で、V4 対 V4、ヘックス、種 1〜4、20 ターンの行動列と手番ごとの盤面を比べる（map_1・map_3・map_6・map_42）。期待: 16 局すべてで一致し、手番あたりの思考時間の中央値の差が 5% 以内
- [ ] **Step 4: 助言の時間を測る** — `pnpm build:wasm && node scripts/advisor_timing.mjs` を `main` とこのブランチで実行する。目標は最初の提案が 1 秒以下
- [ ] **Step 5: 文書を直す** — 設計書 6.6 に「決めたこと」の 1、4、5 と計測した割合を書く。ROADMAP に `detail_coverage` の実行方法を足す
- [ ] **Step 6: 全体を確かめる** — `cargo test`、`cargo clippy --all-targets --all-features -- -D warnings`、`cargo fmt --all -- --check`、`cargo test -p engine --release --test advisor_proposal -- --ignored`、`pnpm -C web test`、`pnpm -C web lint`、`pnpm -C web build`。`maps.test.ts` のマップ数（57 と 56）の失敗は PR 1 より前からのもので、この PR では直さない
- [ ] **Step 7: コミット** — `docs: 詳しい理由の計測結果と設計書を更新する (Refs #33)`。#33 は PR 3 まで続くので、コミットと PR に `Closes` を書かない

## 設計書との対応

| 設計書 10.2 の条件 | タスク |
|---|---|
| 対象のすべての判断で、選んだ手と次点の比較が返る。なければ「ほかに候補なし」 | 2〜8（形は 1） |
| 比較の 1 位が実際の手と一致する。上書きされた手は規則を返す | 2 の `check` で全タスクを確かめる。規則は 3〜8 |
| 対象外の判断では「詳しい理由の記録なし」 | 1、2 |
| 詳しい理由が付いた手の割合 | 9 |
| 既存の AI の行動と思考時間が変わらない | 各タスクの共通の確認、9 |
