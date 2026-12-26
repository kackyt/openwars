# Joint Relay Experiment Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** 個別最良手・被弾予測を候補棄却に使わず、旧11局面で合法なD→A→Bを実Systemで実行し従来案と比較する。
**Architecture:** engine内部のcfg(test)実験moduleに合法3着手列挙とignored再生試験を置く。初期状態から同じAI設定/seed/行動前半を実再生して各分岐の開始状態を揃える。通常AIの既定動作は変更せず、分岐だけD/A/Bの合法手を実適用し、その後は通常AIで自軍/相手の計4手番を進める。
**Tech Stack:** Rust/bevy_ecs/cargo、Python標準ライブラリ。
**Spec:** HANDOFF.md先頭のGoal/Key Decisions/Resume Instructions（ユーザーが「引き継いで実行して」と指示済み）。

## Global Constraints
- 既存未コミット差分を保持、コミット/pushなし。現在featureブランチで実施。
- 日本語の報告・コメント。ゲームの合法性はengineの移動/占領Systemで検証。
- Dの個別最良手・Aの予測生存・Aの選択順位は候補生成の条件にしない。
- 初回は11場面、各最大3候補＋従来案（最大44分岐）。列挙全体は保存し、実行サンプルを真のrecallと称さない。
- 乱数を分岐点でリセットしない。snapshot満タン復元は使わない。各分岐で行動前半・開始状態一致をassert。

## Review Focus
- Dの退去先がA/B/他unitを塞ぐ場合 → 仮占有の後でA/Bの到達を検証し、実3着手の結果も確認。
- 同一Entity indexのgeneration違い → Entity.to_bitsで復元しFaction/位置/HP照合。
- 死亡/終局/手番終了のNone → schedule適用後の状態で停止し無限ループを検出。
- AI所属や燃料弾薬の欠落 → 初期から再生、開始snapshotとGameRng状態の一致をassert。
- 複数候補の選択バイアス → 全列挙数と実行候補を保存し、最大3は異なるD優先の幾何的な代表に限定、最良結果だけを報告しない。

### Task 1: 合法な協働3着手の列挙
**Files:** 新規`engine/src/ai/tactics/v2/capture_relay/joint_experiment.rs`、module接続`capture_relay.rs`。
**Interfaces:** `enumerate(world: &mut World, player: PlayerId, a: Entity, bs: &[Entity]) -> Vec<JointPlan>`、`JointPlan`はA/B/DとD退去先/A退去先/Cを保持。
- [x] `joint_candidates_include_alternative_blocker_move`を既存港fixtureで追加。Dの通常最良手が静止でも、合法なD退去を含み、実Systemの3着手で残290→190になること。空実装でRED。
- [x] `joint_candidates_do_not_veto_predicted_lethal_departure`追加。被弾予測がA HP以上でも合法列を生成、予測値は観測のみ。RED→GREEN。
- [x] 合法性だけで列挙。DはA/B以外の未行動味方、空マスへのWait。Aは空いたD原位置へWait、BはCへCapture。占有をD→A順に更新し各到達/占領可能性を検査。生存/最良手/任務スコアは棄却に使わない。

### Task 2: 正確な再生と分岐比較
**Files:** 上記module、`.tmp/situational/joint_relay_01/`のrunner/集計。
**Interfaces:** ignored test `run_joint_relay_case`は`JOINT_CASE_FILE`と`JOINT_CASE_INDEX`、`JOINT_OUT`を読む。
- [x] 旧JSONのaction_historyから対象Capture Cの手番内indexを取得、そこまで初期から再生し全prefixをassertする。
- [x] 従来案と最大3協働案の分岐ごとに同じ再生を行い、開始盤面（燃料/弾薬/行動済み/物件/資金/RNG含む）一致をassert。3着手を実適用、cooldownも登録。
- [x] 自軍手番完了→相手完了→次自軍完了→次相手完了を観測。A/B/D個別状態、C進捗・取得、双方戦力/拠点/資金/死亡とDの見送る元行動をJSONへ保存。
- [x] jobs8で11場面を実行。予測列挙数/実行数/実完遂数/開始状態不一致を分離して報告。

### Task 3: 検証・チェックポイント
- [x] 関連テスト、cargo test --quiet、clippy全target全feature、fmt --check。
- [x] 今回追加分だけ独立レビュー1回、重要指摘は再現テストで修正。
- [x] 全候補結果を保存し、成功/失敗・局所利益と全体損失を報告。HANDOFF更新。追加フル対局や既定採用はしない。
