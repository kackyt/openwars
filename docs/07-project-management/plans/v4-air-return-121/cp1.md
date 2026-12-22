# #121 CP1 航空機の帰投期限・影実行の実装計画

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans. チェック欄で進捗を管理する。

**Goal:** 降車や攻撃で帰投できなくなる最後の判断と、任務を継続してよい判断を、実行命令を変えずに識別する。

**Architecture:** engine の V4 専用モジュールで、現在地からすぐ帰る場合と選択命令を実行してから帰る場合を別々に評価する。命令発行前だけでなく手番開始時にも観測し、命令なしの機体を落とさない。空港予約・退去指示はCP2、実行命令の変更はCP3。

**Tech Stack:** Rust / bevy_ecs / serde_json、既存の対戦スイープとPython集計。

**Spec:** [#121 調査・計画](../v4-air-return-121.md)

## Global Constraints

- V4のみ、`OPENWARS_TRACE_AIR_RETURN=1` 時のみ診断する。乱数・命令・AI状態を変更しない。地上給油・空母生産・護衛は変更しない。
- 現在の占有を固定した予測。将来の退去を仮定しない。到達不可・占有・補給先喪失を区別する。空港地形の日次免除は所有とは別で、給油成功も保証しない。
- CP0と同じhex・50T・V4対V200・先後別・seed 1,2,3・各1局・jobs=8。基準版は `cd162cb`。コミットは依頼されたdocsまで。

## Review Focus

1. 日次消費前の残量0と消費後0を区別し、最後の移動で0到着を許す。
2. 距離上は届いても経路・占有で使えない空港を除く。
3. 空港喪失時に判断不能で止めない。満載・搭載不適合の空母を数えない。
4. 降車先の歩兵でなく輸送機自身の移動先を検査。搭乗命令の発行者が歩兵でも輸送機を追う。
5. 命令なしと明示的な待機を別集計。影実行の有無で既存命令を変えない。

---

### Task 1: 帰投に使える日数と経路

**対象:** `engine/src/ai/v4/mod.rs`、新規 `engine/src/ai/v4/air_return/{mod.rs,tests.rs}`。

- [x] `cargo test -p engine air_return` で先に失敗を確認。移動力7・日次2・空港外から距離8・障害なしの場合、残12なら1回待てる、10なら今出発して残0到着、9なら間に合わない。移動後に空港外で残2なら次の手番は残0で移動不可。非自軍空港上は日次免除のみ。
- [x] `estimate(board: &ReturnBoard, flight: Flight) -> ReturnEstimate` を実装。`Flight` は機体ID・位置・残燃料・当手番移動可否。出力は補給先ID/座標・到着までの手番・待機可能手番・到着残量、または不可理由。移動済みならまず次の日次更新を通す。手番ごとに `systems/movement.rs:74` の合法移動と燃料費を使い、同一地点で手番も残量も劣る探索状態は再展開しない。目的は現在地で何回待っても帰れるかであり、任務続行後は再計算する。
- [x] 空き空港と占有空港、迂回、全喪失、既存空母の搭載可否・満載をテスト。空母は `systems/transport.rs:34` の搭載条件と実際の命令で受け入れられる場合だけ。`cargo test -p engine air_return` が全件成功すること。

### Task 2: 手番開始・命令直前の影実行

**対象:** 新規 `engine/src/ai/v4/air_return/shadow.rs`、`engine/src/ai/runtime/turn.rs` の手番開始、`issue_unit_command_from`、`issue_transport_command`。

- [x] テストで `Drop` は `(14,5)` を使用し `(15,4)` を使わない、歩兵の `Load` は輸送機を参照、攻撃・待機は移動費を1回だけ引く、未発行機も手番開始に記録されることを先に確認する。
- [x] `trace_start(world: &mut World, player: PlayerId)` と `trace_command(world: &mut World, entity: Entity, command: &AiCommand)` を実装。診断無効時は盤面構築前に戻る。`AIR_RETURN` JSON行に手番・陣営・機体ID・命令種・移動前後の座標と燃料・現在と行動後の見積り・判定理由を出す。帰投不能が既に成立していた場合と新たに生じた場合を分ける。
- [ ] `cargo test -p engine air_return`。map_18後手seed 1 T10の輸送ヘリ `4294967358` の降車、map_3後手seed 1 T45/T47の隣接機、余裕のある継続例を確認。占有だけが障害なら「要調整」であり救済成功としない。

### Task 3: 18局照合と次段階の判断

**対象:** 同ディレクトリに `compare_shadow.py` と結果記録。CP0の `audit.py` と観測版の個体IDを利用。

- [x] 欠局、同じ個体への重複警告、未発行を区別するテストを先に作る。診断が無い局は検出0件とせずエラーにする。
- [ ] 固定release版で診断ON/OFFと基準版を比較。`scripts/compare_action_histories.py --expected-games 18` が各18/18一致すること。差があれば集計を採用しない。
- [ ] CP0の257機に対し、最後の帰投余地喪失以前に警告した機数、手遅れで初検出、未検出を先後・機種別に集計。生還機への警告は偽陽性と即断せず、後で空港が空いた例と区別。命令を変えていないので救済数とは呼ばない。
- [x] `cargo test`、`cargo clippy --all-targets --all-features -- -D warnings`、`cargo fmt --all -- --check` を実行し結果を記録。CP2へ進む前に検出漏れと実例を報告する。
