# V4 陣地部分保持 CP B0 Implementation Plan

> **実装担当へ:** `superpowers:subagent-driven-development` と `superpowers:test-driven-development` に従う。今回は CP B0 まで。

**目標:** 地形で選んだ陣地線に、砲座への脅威を減らす歩兵だけを置き、小マップ V4 の分岐対局で因果を確認する。

**構成:** 初期地形上の切断面、仮盤面での危険度と保持割当、拡張戦術の終了位置制約を分離する。既存の到着診断は別経路のまま残す。

**技術:** Rust、Bevy ECS、既存の移動・戦闘ルール、固定条件の分岐対戦。

**設計:** [v4-hold-line-mission.md](../../07-project-management/plans/v4-hold-line-mission.md) v0.2.0 §4–5。

## 共通制約

- CP A の既存未コミット変更を土台にする。今回もコミット・プッシュしない。現在のブランチを継続し、実装担当は同時に1名のみ。
- 地形・部隊状態から導出し、マップ名・座標・手番・兵数や新しい調整用の重み・閾値は加えない。
- 生産、既存の占領・緊急迎撃・回復の優先、標準経路と別 AI 版の挙動を変えない。
- B0 は seed 2・3 の T2〜T8 の比較、最大4分岐。CP B/C の全局比較は行わない。
- 未採用の挙動は `OPENWARS_V4_PARTIAL_HOLD_LINE=1` でのみ有効にし、同一バイナリでフラグ有無を比較する。既定挙動は変更しない。

## レビュー重点

- 水域と両方向端点の切断、二本の通路、候補の一マスも冗長でないこと。
- 敵占有・味方占有・燃料・ZOC を仮盤面の移動と実行で一致させる。
- 砲座の脅威を減らすために元位置が空く損も数える。二重割当・脅威不変での増員を許さない。
- 占領・迎撃・回復を奪わず、保持役の攻撃／待機の終了位置を固定。抜けた敵だけで保持を破棄しない。
- 実砲座がない序盤も足場を評価し、試験を実行できなかった場合は成功扱いしない。

### Task 1: 地形からの切断面

**対象:** `engine/src/ai/v4/hold_line/terrain.rs` を新規追加。親 `engine/src/ai/v4/hold_line.rs` は `pub(crate) mod terrain;` の宣言だけ変更する。その他のファイルは変更しない。

**インターフェース:** `pub(crate) fn select_terrain_line(map: &Map, master: &MasterDataRegistry, ours: &[GridPosition], theirs: &[GridPosition]) -> Option<TerrainLine>`、`pub(crate) struct TerrainLine { pub(crate) cells: Vec<GridPosition>, pub(crate) home: HashSet<GridPosition> }`。`HashSet` は `crate::collections`。マスは `(y,x)` 順。起点情報は後続タスクから渡す。§4.2 の地形防御走査・圧縮・決定的比較を実装する。

- [x] `terrain_line_selects_all_nine_forest_cells` で map_42 の `(1..=9, 7)` を読取 fixture として検証、端点除外・自軍側を確認する。
- [x] `terrain_line_requires_both_routes` と `terrain_line_skips_disconnected_sides` で二本の独立した通路を両方塞ぐこと、水域のみで分離済みなら `None` を確認する。
- [x] `cargo test -p engine --lib terrain_line` の RED を観測した後、純粋な選定を実装し GREEN を確認する。未接続のため一時的に参照がまだ無い型・関数を最終的に integration で使用する。

### Task 2: 部分保持割当と拡張戦術

**対象:** `engine/src/ai/v4/hold_line/` の手番計画・脅威評価、対局の初期端点、V4 Extended の手番／小マップ戦術の最小限の接続。Task 1 の `TerrainLine` を使用する。§4.3–4.6 を規範とする。

- [ ] 支援対象が実砲座／予定砲座／未展開時の足場のいずれかに分類されることと、合法な敵の一手を数えるテストを書く。特に隣の保持兵の ZOC が敵の停止位置を変えることを検証する。
- [ ] 割当の RED を書く。元マスを空けた結果を含め、安全性が厳密に改善する組だけ採り、予約済みの兵・マスを再選択せず、追加改善がなければ未占位を残す。侵入済みの敵がいても、後続の脅威を減らす組は採る。
- [ ] `TerrainLine` の選定を起点に、通常の敵追跡とは別の保持として拡張戦術だけに接続する。`cargo test -p engine --lib hold_line` で対象テストを GREEN にする。合法な攻撃の終了位置・待機・契約保護・回復を回帰テストする。
- [ ] 手番の判断は割当前後の危険度と移動先・主要棄却理由を読み取れるようにし、保持を他の AI に波及させない。

### Task 3: CP B0 の検証

- [x] `cargo fmt --all -- --check`、`cargo clippy --all-targets --all-features -- -D warnings`、`cargo test` と release ビルドを実行する。
- [ ] 独立レビューを受け、重要な点を単体テストで修正する。
- [x] 固定条件の T2〜T8 分岐を条件ごとに比較する。T1から実エンジンで再生し、最初の分岐までの行動列が一致することを確かめる。新規全局なし。CP B に進む前で止める。

## 実施結果: 保留

4分岐を消化し、試験側の449回の計画がすべて `no_eligible_holder`。保持の実行は0、行動列は保存済み lean1 と一致した。対象兵の一律除外と予定砲座の仮置換を修正したが、修正後の分岐は未実施。効果の実測と保持行動の統合回帰は未完了で、既定は無効のまま。詳細: `.tmp/lean/hold-line-cp-b0/cp-b0-findings.md`。
