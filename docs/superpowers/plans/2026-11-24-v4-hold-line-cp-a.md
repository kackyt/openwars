# V4 陣地線 CP A Implementation Plan

> **実装担当へ:** `superpowers:executing-plans` または `superpowers:subagent-driven-development` を使用する。各工程をチェックボックスで記録する。

**目標:** V4 小規模マップの陣地線を選ぶ純関数と、後攻の同着を許すべきかを判断できる読み取り専用診断を追加する。

**構成:** 既存の地上移動ターン計算からマス別到着表を組み、純関数で切断面と地形防御を評価する。対戦サーバーは明示的な診断有効時のみ、行動ループの前に結果を読み取り、既存の対戦評価スクリプトはそれを JSONL に転記する。

**技術:** Rust、Bevy ECS、Serde JSON、Python 対戦評価スクリプト。

**設計:** [v4-hold-line-mission.md](../../07-project-management/plans/v4-hold-line-mission.md) §4.1〜4.2、§4.6、§5 CP A、§6.1。

## 共通制約

- CP A は観測のみ。任務、配備、戦術、行動順、生産を変えない。CP B・C には進まない。
- マップ名・行番号・補正点・調整閾値で選定しない。地形防御はマスターデータを使う。
- 正式候補では後攻の同着を敵先着とする。境界の外側1層を加えた場合は別の診断にのみ出す。
- 比較は lean1（`0abd884`、統合生産有効、map_42、後攻 V4 対 V200、Hex、seed 1〜12、50T）。新規実行は12局、並列8、各seed 1局。
- 変更のコミット・プッシュはしない。バイナリとログは `.tmp/` に置く。

## レビュー重点

- 水域・切断済みの島を前線と誤認しない → タスク1の非連結テスト。
- 橋が2本ある盤面で一方のみを切断面と誤認しない → タスク1の別経路テスト。
- 層サイズや走査順により地形防御の順位が変わらない → タスク1の平均比較・順序テスト。
- 現在の前線に敵が入り込んだとき、敵から自軍拠点への抜け道を見逃さない → タスク1の突破済みテスト。
- 移動・生産後の状態を当該手番の入力と取り違えない → タスク2の開始時点テストと行動列比較。

### Task 1: 陣地線の純粋な選定

**対象:** `engine/src/ai/v4/hold_line.rs` を追加し、`engine/src/ai/v4/mod.rs` から登録する。

**インターフェース:** `select_hold_line(tiles: &[HoldLineTile], adjacent: impl Fn(GridPosition) -> Vec<GridPosition>, protected: &[GridPosition], enemy_sources: &[GridPosition], moves_first: bool) -> HoldLineSelection`。`HoldLineTile` は座標・両軍の到着 `Option<u32>`・地形防御を持つ。返却値は厳密候補、外側1層を含めた候補と、各候補層の診断（マス・到着差・平均計算用の防御合計とマス数・棄却理由）。

- [x] `rear_player_tie_is_not_first_arrival` を書く。手前の平地5、同着の森20、奥の敵先着を置き、後攻の厳密候補は平地、外側1層を加えた候補は森とする。先攻の厳密候補は森とする。
- [x] `two_bridges_require_both_paths_to_be_cut`、`disconnected_island_is_not_a_line`、`enemy_already_past_layer_invalidates_it` を書く。並行する2経路は双方を横切る必要があり、敵から自軍物件へ到達可能な経路が元々ない場合も線なしとする。
- [x] `compares_mean_defense_and_is_order_independent` を書く。効果20の1マスと効果5の複数マスなら前者を選び、入力順を反転しても同じ。同平均なら敵側の層を選ぶ。
- [x] `cargo test -p engine hold_line` で RED を確認する。
- [x] 到着表で先着領域を作り、その自軍側境界を層0、隣接する敵側を層1とする。各層を取り除いて敵側から自軍物件に到達できないことを確認する。候補無しと切断条件不成立を区別する。平均防御は合計とマス数の交差積で比較し、ログの座標は `(y, x)` 順に揃える。
- [x] `cargo test -p engine hold_line` で GREEN を確認する。

### Task 2: 観測経路と12局の比較

**対象:** `engine/src/ai/v4/hold_line.rs`、`engine/src/ai/v4/mod.rs`、`engine/src/ai/code_path.rs`、`engine/src/ai/strategy_profile.rs`、`mcp-server/src/main.rs`、`scripts/eval_matchup.py`。

**インターフェース:** `hold_line_diagnostics_for_player(world: &World, player_id: PlayerId) -> Option<serde_json::Value>`。サーバーの手番応答と JSONL のキーは `hold_line`。有効化は診断専用の `OPENWARS_TRACE_HOLD_LINE=1`。

- [x] `hold_line_trace_uses_turn_start_and_extended_v4_only` を追加し、手番開始盤面の到着0が記録され、通常経路・V200 では診断なしになることを検証する。評価側では `hold_line` がある応答のみ、同じ seed・round・player_id の出力に付くことを確認する。
- [x] 対象テストを先に実行し RED を確認する。
- [x] 地形と盤上の地上ユニットを収集し、既存の `calculate_source_turn_distances_cached` により両軍それぞれの部隊からの最短と首都からの生産＋1手番を比較する。到達不能は `None` とし、航空・海上・搭載中ユニットは到着起点から除く。地形による切断の検査とユニット占有による到着見積もりを混同しない。
- [x] 手番の行動ループより前に診断を1回だけ呼び、AI の計画・実行状態には渡さない。`eval_matchup.py` で当該手番の JSONL に転記し、対象テストを GREEN にする。
- [x] `cargo fmt --all -- --check`、`cargo clippy --all-targets --all-features -- -D warnings`、`cargo test` の結果を確認する。
- [x] `cargo build --release -p mcp-server` で作ったバイナリを計測用に固定する。`OPENWARS_UNIFIED_PRODUCTION=1` と診断有効化の下で `scripts/eval_matchup.py --mode batch --map map_42 --p1 V4 --p2 V200 --player-order swapped --seeds 1,2,3,4,5,6,7,8,9,10,11,12 --games 1 --jobs 8 --max-turns 50` を、固定バイナリ・JSON・JSONL 出力先を指定して実行する。
- [x] `.tmp/lean/trace42/result.json` と `.tmp/lean/trace42b/result.json` の12局を seed で突合する。勝敗と両軍の手番ごとの `actions` を比較し、差があれば最初の相違を示す。基準の後攻592手番の診断が揃うことを確認する。
- [x] seed ごとの T6〜18 と全体で、森の行を含むか・森の行だけになるか・同着マス数・外側1層を含む場合の変化・切断条件により選ばれなかった理由を集計する。CP A として12局の消化数、W/J/D/L、同着扱いの推奨と根拠を報告し、CP B の前で停止する。

## 診断の判定範囲

- CP A は隣接1マス外側を比較する。全層を移動ターン距離で列挙した結果ではない。
- 到着表は既存の総移動コスト÷移動力による近似。元設計が参照する進軍路の要衝の厳密な移動ターン計算と同一とはみなさない。
- 敵が既にいる、または自軍到着の見積もりがないマスを含む候補は、保持できる線に数えない。初回診断版の候補層・到着表を保存し、この追加規則は同じトレースに適用して集計する。追加対局なし。
