# Handoff: 助言出力と基本の理由（#33 の PR 1）の実装

**Generated**: 2026-12-25 22:10
**Branch**: `feature/33-llm-advisor-design`（push していない。先頭 `fc1bd2b`）
**Status**: In Progress — 11 タスク中 3 つ完了、Task 4 は途中

前の HANDOFF.md（map_37、2026-12-24）は `HANDOFF-20261224.md` にある。

## Goal

[計画書](docs/superpowers/plans/2026-12-25-advisor-engine-output.md)を `/superpowers:subagent-driven-development` で実装する。盤面分析・候補一覧・手の比較・手の実行を、理由つきで `engine` から取り出し、WASM と MCP から使えるようにする。設計書は[こちら](docs/superpowers/specs/2026-12-25-llm-advisor-design.md)（6 章、10.1）。

## Completed（どれもレビュー済み）

- [x] Task 1 `c122360`: 命令の実行を `GameSession` に集め、`wasm.rs` をその窓口にした
- [x] Task 2 `0c6fc68`: 対局と同じ命令を受け取る控えの盤面 `Advisor`
- [x] Task 3 `e6bde78` `fc1bd2b`: V4 がどの判断で手を決めたかの記録（36 種）

## Not Yet Done

- [ ] Task 4: 手の型と合法性。**途中のコードがあり、コンパイルが通らない**
- [ ] Task 5〜11: 提案と理由、脅威の予測、比較、候補一覧、盤面分析、WASM/MCP の窓口、計測と仕上げ
- [ ] ブランチ全体の最終レビュー、PR の作成（`Closes` は書かない。#33 は PR 3 まで続く）

## Failed Approaches (Don't Repeat These)

- **Task 3 を計画の表どおり 33 種で作る**: #146 で `single_bridge` が増えていて足りなかった。さらに、V4 は待機の命令を、発行の直前に給油や着陸へ差し替える（既定で有効）。そのままでは元の手の理由が付くので、`LandingInstead` と `GroundRefuel` を足して 36 種にした。
- **`capture` の外で書かれないことを、空の `capture` の結果で確かめる**（計画のテスト）: `capture` は開始時に記録を新しくするので、必ず通ってしまう。直前に `assert!(!recording())` で確かめる形に直した。
- **サブエージェントが報告したテスト件数をそのまま信じる**: 1723 や 1700 という数え違いがあった。正しくは、基準 1707、Task 2 の後 1715、Task 3 の後 1725（最後の数は報告値）。

## Key Decisions

全部の判断と理由は台帳（`progress.md` の Rulings）にある。残りの作業に効くもの:

| 決定 | 理由 |
|---|---|
| worktree を作らず、このチェックアウトで作業する | 専用ブランチの上にいて、未コミットだったのは未追跡ファイルだけだった |
| Task 5 で `engine/src/ai/v4/ground_refuel/shadow.rs` の thread_local `PLAN` を World ごとに分ける（または無害だとテストで示す） | 全 World で 1 枠なので、控えの V4 が対局側の AI の計画を作り直し、敵の手が変わり得る |
| Task 5 で `keep_return::review` が差し替えた手に、既存の層 `KeepReturn` を付ける（優先度と点数は捨てる） | 元の手の理由が残る。給油・着陸と同じ問題 |
| Task 5 の「V4 と手順が一致」テストに map_5 も入れる | 一本橋の専用戦術が新しく入った |
| `reset_turn_plan` が消す Resource は、計画の一覧に加えて `engine/src/ai` の全 Resource を調べて決める | 計画の一覧に、手番内の状態の漏れがあり得る |
| 統合テストは公開 API（`compare` / `analyze`）を通す | `facts` と `forecast` は `pub(crate)` で、`engine/tests` から呼べない |
| コミットの末尾は `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>` | 計画書の指定 |

## Current State

**Working**: `fc1bd2b` では全テスト・fmt・clippy が成功（Task 3 の報告）。map_1・map_5・map_6 の AI の診断ログは、実装前と全行一致。

**Broken**: 作業ツリー（Task 4 の途中）は `engine` がコンパイルできない。

```
error[E0599]: no method named `is_destroyed` found for reference `&components::unit::Health`
   --> engine\src\advisor\moves.rs:456:33
help: trait `Damagable` ... use crate::components::unit::Damagable;
```

この後に別のエラーが出るかは未確認。Task 4 のテストは 1 度も通っていない。

**Uncommitted Changes**（Task 4 の途中。ほかの未追跡ファイルは以前からユーザーのもの）:
- `engine/src/advisor/moves.rs`（新規 579 行。型、変換、`validate` は一通り書かれている）
- `engine/tests/advisor_moves.rs`（新規 382 行、テスト 8 本）
- `engine/src/advisor/mod.rs`（`pub mod moves;` だけ。`AdvisorError::IllegalMove` はまだ）
- `engine/tests/support/advisor_game.rs`（平地 12×12 の盤面を作る補助関数）

**前からある失敗**: `pnpm -C web test` は 28 passed / 2 failed が基準（`maps.test.ts` の 57 と 56、`gameStore.test.ts` の localStorage）。この PR では直していない。

## Files to Know

`W = .superpowers/sdd/2026-12-25-advisor-engine-output/`（git 管理外。`git clean -fdx` で消える）

| File | Why It Matters |
|---|---|
| `W/progress.md` | 台帳。進み具合、判断、後回しの指摘 |
| `W/common.md` | サブエージェント共通の環境・制約 |
| `W/task-N-brief.md` | 各タスクの要件 |
| `W/task-4-notes.md` | Task 4 に親が足した要件 |
| `W/reviewer-rules.md`、`W/re-review-rules.md` | レビュアーへの指示 |
| `.tmp/sdd/baseline/mcp-server.exe` | 実装前のバイナリ。Task 11 でも比較に使えるので消さない |

## Code Context

```rust
// engine/src/session/mod.rs
impl GameSession {
    pub fn submit(&mut self, commands: &[GameCommand]) -> StepOutcome;
    pub fn step_ai(&mut self) -> AiStep;
    pub fn advisor_mut(&mut self) -> (&World, &mut Advisor);
}
// engine/src/session/command.rs
pub fn send_commands(world: &mut World, commands: &[GameCommand]);
pub fn pending_commands(world: &World) -> Vec<GameCommand>;
pub fn discard_pending_commands(world: &mut World);
// engine/src/advisor/mod.rs
impl Advisor {
    pub fn observe(&mut self, commands: &[GameCommand]);  // 控えにも適用し、版を 1 進める
    pub fn version(&self) -> BoardVersion;
    pub fn check_sync(&self, real: &World) -> Result<(), AdvisorError>;
}
// engine/src/ai/decision_record.rs
pub(crate) struct DecisionRecord { pub layer: Option<DecisionLayer>, pub tactics: Option<TacticsChoice> }
pub(crate) fn capture<T>(run: impl FnOnce() -> T) -> (T, DecisionRecord);
pub(crate) fn note_replacement(entity: Entity, layer: DecisionLayer);  // 差し替えた手。優先度と点数を捨てる
```

- `schedule.run` は内部でも `update_all_events` を 1 回実行する（`engine/src/setup.rs` の 58 行付近）。
- 拒否された生産は、命令も層もなく `None` を返す。Task 5 の `propose` は、これを手番終了と扱わず、次の 1 手を求める。
- Task 5 で `decision_record.rs` の項目を使い始めたら、`expect(dead_code)` を外す。

## Resume Instructions

1. `/superpowers:subagent-driven-development` を計画書のパス付きで始め、`W/progress.md` を読む。Task 1〜3 はやり直さない。
2. Task 4 を新しい実装者に頼む。渡すもの: `W/task-4-brief.md`、`W/task-4-notes.md`、`W/common.md`、途中のコードの場所、上のコンパイルエラー。レビューの BASE は `fc1bd2b`。途中のコードは未レビューなので、要件と照らしてから使うよう伝える。
3. `cargo test -p engine --test advisor_moves` を実行する。
   - Expected: 全件成功（計画の 4 本と、足した 4 本）
   - 失敗したら: `to_commands` の形が `engine/src/ai/runtime/issue.rs` と同じかを最初に見る
4. コミット（`feat(advisor): 手の型と合法性の判定を追加する (Refs #33)`）、レビュー、台帳への記入をしてから Task 5 へ進む。Task 5 には上の Key Decisions と、台帳の T2-a〜T2-d も渡す。

## Setup Required

`node` と `pnpm` は PATH にない。Git Bash では先に:

```bash
export PATH="/c/Users/t_kak/AppData/Roaming/fnm/node-versions/v26.13.1/installation:/c/Users/t_kak/AppData/Roaming/npm:$PATH"
```

## Warnings

- ユーザーの未追跡ファイルが多い。`git add -A`、`git stash`、`git clean` は使わず、ファイルを指定して add する。
- 遅い確認は、ビルドを 1 回にまとめ、独立したテストの実行ファイルや対局（最大 8）を同時に走らせる。確認の回数や範囲は減らさない。
- 後回しにした小さな指摘（台帳の T1-a〜T1-d）は、最終レビューで扱う。
