# 占領前倒し優先の協働選択 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** 通常AIが合法な2/3体協働を占領前倒し優先で自動採用する実験モードを実装し、固定バイナリで40局比較する。
**Architecture:** 共通列挙器、3自軍手番の固定HP占領予定、被弾同点比較、段階付き当手番契約を分離する。正本任務移管と両軍完全先読みは実装しない。
**Tech Stack:** Rust/bevy_ecs/cargo、Python標準ライブラリ。
**Spec:** docs/superpowers/specs/2026-11-18-capture-cooperation-design.md

## Global Constraints
- 実験モードcapture_cooperation、既定と旧モード維持。日本語コメント。
- 既存未コミット差分を保持。コミット/pushなし。インライン実装で同じ文脈を維持。
- 占領前倒し差が主、予測損失は同点比較だけ。絶対生存・個別最良手を生成条件にしない。
- 固定HP予測と実取得は別。元任務を永続的に交換したとは扱わない。
- map_1/2/12/32/42、V4対V200、先後、seed1/2、60ラウンド、hex、jobs8、同一seed反復なし。

## Review Focus
- Bの元Captureを残して二重計上しない → Task1の相殺テスト。
- 移動したA/Dに当手番Captureを加算しない → Task1の初手遅延テスト。
- D実行後の失効で盤面や行動済みを巻き戻さない → Task2の失効テスト。
- 最終Captureが終局手でも実完遂を観測する → Task2のsettleテスト。
- 実験無効/他AIの行動を変えない → Task3の基準比較とモード分離テスト。

### Task1: 候補列挙と占領予定比較
**Files:** capture_relay/cooperative.rs、cooperative/{candidates,forecast}.rs、joint_experiment.rs、capture_relay_tests/cooperation.rs。
**Interfaces:** `cooperative::propose(world, board, actions, assault, path) -> Option<(Entity,AiCommand)>`。`Plan`はsteps Vecとtarget。`forecast::lead(world,actions,plan,path,board) -> i32`。
- [x] 港fixtureで自動提案が出るテスト、同じ完了手番ならNoneのテストを追加しREDを確認。
- [x] 被弾>=HPでも正の占領差なら提案するREDテスト。
- [x] 別Captureの遅延で前倒し差が0となるテスト、移動したA/Dの当手番Captureを計上しないテスト。
- [x] 合法2/3着手を共通列挙。旧3着手の公開形はadapterで維持し、旧再生を壊さない。
- [x] 固定HP3手番予定で差を比較。被弾損失差・着手数・安定順で同点を解決。
- [x] `cargo test -p engine --lib cooperation`が成功。

### Task2: 段階契約と両経路接続
**Files:** cooperative.rs、cooperative/contract.rs、capture_relay.rs、v2.rs、cooperation.rsテスト。
**Interfaces:** `resume_pending(world,player,skip,path) -> Option<(Entity,AiCommand)>`、`settle(world)`、`discard(world)`。モード指定を保持して旧resumerとdispatchする。
- [x] 実Systemで2/3着手を順次完遂するテストを追加しREDを確認。
- [x] D/Aの実完了確認、B失効、二重発行、skip/turn/player/経路変更、完遂settleのテスト。
- [x] 発行済み段階/次段階を保持し、各段階を実盤面で再検証する。失効時は未実行部分だけ解除。
- [x] 実験モードと共通propose/resume/settleへ接続。Aが通常の選択手でなくても走査する。
- [x] 診断に主評価差、通常手、組の命令列、選択/再開/実完遂/失効を出力。
- [x] 関連テスト成功。全cargo test、clippy、fmt成功。

### Task3: 独立レビュー1回と固定バイナリ40局
**Files:** .tmp/situational/capture_cooperation_01/配下のmanifest、スクリプト、結果。
- [x] 今回追加分を独立レビュー1回。重大度で絞らず報告し、再現可能な不具合を修正。
- [x] releaseのmcp-serverを別名固定。SHA256と評価条件をmanifestへ記録。
- [x] run_matchup_sweep.pyでbaseline/capture_cooperationを40局比較。既存結果は上書きしない。
- [x] 全実戦完了・実行エラー、介入/完遂、対象実取得、他物件取得、通常/上限勝敗・決着を集計。
- [x] 設計の弱点・未評価を含め結果を報告。HANDOFF更新、既定採用せず停止。
