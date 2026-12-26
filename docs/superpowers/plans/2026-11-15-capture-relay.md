# 退去→交代占領 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 実ログから縮約した港のREDテストを、2体2行動の候補生成・選択・後続保持によってGREENにする。

**Architecture:** 通常経路V4の実験モード `OPENWARS_EXP_ORDER_POLICY=vacate_pair` のみで動かす。現在の盤面を読み取り専用で観察し、A退去後の占有と合法手索引が一致する仮盤面を作る。採用したBの交代占領はECS Resourceに保持し、次の手番処理入口で再検証して発行する。

**Tech Stack:** Rust / bevy_ecs / 既存の移動・占領システム。

**Spec:** HANDOFF.md のKey Decisions、Resume Instructions、および本計画の設計要約。ユーザー指定により実ログから縮約した小盤面の単体テストを使う。

## 設計要約

- 目的は、HP1歩兵の占領継続より、満タン歩兵への交代が有利な実例を扱うこと。
- 比較対象は同じA/Bの「A占領継続＋B通常最良手」と「A退去＋B交代占領」。行動優先度の数値を加算しない。
- 第1段階の利益は、残り占領ポイントと各歩兵の占領力から計算する完了ターン数の厳密な短縮とする。Bに別拠点の即時占領や攻撃などがある場合は、今回の限定試作では交代を採らない。Bの元案が通常待機・移動の場合だけ対象にする。
- Aの退去先は合法な空きマスから選ぶ。退去先競合を除外し、敵攻撃への露出増加は既存の脅威評価を使って保守的に棄却する。退去先がないなら現行案を保持する。
- 後続は同じ手番・同じプレイヤー・Aが実際に退去済み・Bが生存し未行動・対象が未所有で合法に到達可能な場合だけ実行する。条件が崩れれば破棄して通常処理へ戻る。
- 大域の戦術選択を一律に追い越さず、現在選ばれるAの占領継続を、利益のある交代案で置き換える。より高い優先度の無関係な行動はそのまま実行する。
- 非目標: HP満タン同士の前進交代、一般的な協働探索、全World clone、計算コスト最適化、小規模経路変更、既存試作の採用・コミット。

## Approaches

1. 占領スコアを下げる／低HPなら一律退去: 簡単だがBの実行を保証できず、退去だけで終わるため不採用。
2. 独立した2体2行動の候補と後続Resource: 仮盤面と手番入口の接続が必要だが、合法性と完遂を検証できる。handoffの合意を実現する採用案。
3. World全体を複製して多手探索: 今回の限定試作には過大なため不採用。

## Global Constraints

- 全報告とコメントは日本語。
- 既存の未コミット差分を保持する。コミット・pushしない。
- マップ名・座標・seed・Entity IDを本番条件へ埋め込まない。
- 既定モード、V1〜V3/V200、小規模経路、local/drop_guard/no_front_firstの動作を変えない。
- テスト用に環境変数を並列変更しない。モードを明示できる内部入口で試験する。
- 本計画の実装・単体検証後にチェックポイントを置く。対局は自動で開始しない。

## Review Focus

- 仮占有だけ変更し内部の位置索引が古いまま残ると、Bの合法性判定が誤る。
- Aの移動失敗やBの死亡・行動済み・輸送化後に後続を実行してはならない。
- turn/player変更・ゲーム終了後に古い後続を持ち越してはならない。
- Bの別拠点占領や攻撃を捨てて見かけの完了短縮だけを取ってはならない。
- 実験無効時に候補生成や後続Resourceが他経路の判断へ影響してはならない。

### Task 1: 仮盤面と退去→交代占領候補

**Files:**
- Modify: engine/src/ai/context/tactical.rs
- Modify: engine/src/ai/tactics/v2.rs
- Create: engine/src/ai/tactics/v2/capture_relay.rs
- Test: engine/src/ai/tactics/v2/capture_relay_tests.rs

**Interfaces:**
- Consumes: TacticalBoard / UnitTactics / best_action_for_unit / calculate_reachable_tiles。
- Produces: AiTacticalSnapshot::with_unit_moved(&self, entity: Entity, destination: GridPosition) -> Option<Self>。内部unit位置とunits_by_positionを同時に更新する読み取り専用コピー。
- Produces: capture_relayの候補生成口。選択済みAの占領を受け、退去命令・Bの後続・比較根拠を返す。Worldは変更しない。

- [ ] 既存REDを再実行して失敗理由を確認する。明示的な実験モード入口へテストを接続する。
- [ ] 仮位置索引の一致、B到達不可、退去先競合、B別拠点占領、完了短縮なしのテストを追加してREDを確認する。
- [ ] 仮位置変更APIと、現行A/B案対交代案の限定比較を実装する。
- [ ] 同じ2体の比較根拠と候補・採用を既存の任意診断形式に合わせて記録する。
- [ ] 新しい単体テストを実行し、成立候補だけが採用されることを確認する。

### Task 2: 後続保持と手番入口への接続

**Files:**
- Modify: engine/src/ai/tactics/v2/capture_relay.rs
- Modify: engine/src/ai/runtime/turn.rs
- Test: engine/src/ai/tactics/v2/capture_relay_tests.rs

**Interfaces:**
- Produces: capture_relay::take_pending(world: &mut World, player_id: PlayerId, skip: &HashSet<Entity>) -> Option<(Entity, AiCommand)>。
- Produces: 採用時にのみ作るPendingCaptureRelay Resource。A/B、元の拠点、実退去先、turn、active_player_index、playerを保持する。

- [ ] A未退去・B死亡/行動済み・対象再占有・ターン/プレイヤー変更・ゲーム終了で破棄するテストを追加する。
- [ ] 後続保持と現在盤面による到達・占領合法性再検証を実装する。
- [ ] 通常戦術の直呼びと手番処理入口の両方で後続を再開できるようにする。初期化時に後続を落とさない。
- [ ] モード無効・小規模経路・他AIで現行の占領継続が維持されるテストを追加する。
- [ ] 既存の港REDが退去→交代占領→残190の実状態までGREENになることを確認する。

### Task 3: 統合検証とチェックポイント

- [x] cargo test を実行する。失敗があれば名前と出力を報告する。（2026-11-15、cargo test --quiet終了コード0。全体1266 passed/0 failed/19 ignored）
- [x] cargo clippy --all-targets --all-features -- -D warnings を実行する。（2026-11-15、終了コード0）
- [x] cargo fmt --all -- --check を実行する。（2026-11-15、終了コード0）
- [x] 差分を確認し、今回の変更と既存差分を区別して報告する。対局評価はこの段階では実施しない。（今回の検証継続ではcapture_relay_tests.rsにruntime統合テスト1件のみ追加。本番コード変更なし。独立レビューは保存beforeとの比較で今回実装分のみ確認）

## 2026-11-15 検証チェックポイント

限定13件＋追加runtime統合テストが成功。TRACEのcandidate/adopted/resumed/completedを実出力確認。全体テスト・Clippy・整形check成功。コミット・固定exe作成・対局なし。

残制約（検証直後）: 終局時のcompleted診断欠落と、B側の被弾悪化棄却・無関係な高優先行動維持の直接回帰テスト不足2点。正式採用・対局効果は未判定。

## 2026-11-15 追加承認: 診断修正と実対局

ユーザーの追加指示により終局診断を修正。実首都占領勝利後も診断が(0 completed, 0 aborted)となるREDを確認し、capture_property_system直後にsettle_issuedを接続してGREEN。勝利時completed1件／発行後拒否時aborted1件／再System実行で二重計上なしを検証。限定15件、全体1267 passed/0 failed/19 ignored、Clippy、整形check、releaseビルドが成功。

固定exeの実験無効／vacate_pair有効を、map_33 seed5・map_40 seed2、V4後攻対V200、hex、上限60、各条件1局（計4局）、jobs8で比較完了。map33は両版48T通常勝利・行動列一致・候補0。map40は基準60T上限判定勝ち／候補60T通常勝利、候補14案・採用2・実完遂2・破棄0。T31までの盤面・行動列一致を確認し、T32の最初の交代分岐で都市(1,22)の実所有化がT34→T33へ1ターン短縮。一般的な勝率改善や通常勝利への因果は未立証。診断以外の戦術コードは変更していない。詳細は.superpowers/sdd/2026-11-15-capture-relay/progress.mdと.tmp/situational/vacate_pair_02/参照。B側安全条件・高優先行動維持の直接回帰テスト不足2点は引き続き保留。

## 異なるseedでの追加評価（2026-11-15）

同一固定exeでmap33/map40×seed1,3,4×基準/候補の計12局を追加。両版6/6通常勝利。決着は2組短縮・3組遅延・1組同じ、平均51.0→51.67T。採用7・実完遂7・破棄0で実行は成立。交代が発生した5局すべてで初分岐が交代に一致し、最初の対象拠点の実所有化が1T早まった。しかし局所短縮は総合的な早期勝利に直結しておらず、既定採用は勧めない。map33 seed1は予測短縮5Tに対し実短縮1Tという制約も確認。追加12局で停止し、次は遅延3局の判断トレース調査を候補としてユーザーへ返す。原データ・集計は.tmp/situational/vacate_pair_03/、詳細は台帳。ソース変更・再ビルド・コミットなし。
