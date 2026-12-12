# スクリプトと診断出力の目録

目次: 1. このスキルのスクリプト / 2. リポジトリの評価・分析スクリプト / 3. 診断用の環境変数 / 4. 分岐シミュレーターの環境変数

すべてリポジトリ直下から実行する。`<out>` は既存結果を上書きしない新しいディレクトリにする。

## 1. このスキルのスクリプト（`../scripts/`）

入力はどれも `--input 名前=<sweepの--out-dir>[@変種]`。`@変種` で同じスイープの `games/<変種>/` だけを読む。

| スクリプト | 用途 | 主な引数 |
|---|---|---|
| [aggregate_sweep.py](../scripts/aggregate_sweep.py) | マップ×先後ごとの勝敗・決着種別・終局ターン・思考時間と、T10刻みの拠点数・個体数・積載・資金（平均±母標準偏差、n併記）。`aggregate.md/json`、`games.csv`、`snapshots.csv` を出す。局数・マップ・seed・入力間の局集合・metrics との拠点数一致を検証し、不一致なら exit 2 | `--out-dir`（既存ファイルがあれば停止）、`--expected-games`、`--expected-maps`、`--expected-seeds 1-4`、`--max-turns` |
| [gun_screen_audit.py](../scripts/gun_screen_audit.py) | 運ぶ砲の降車ごとに、前衛が前に出ていたか・直後の被弾・前衛の兵種。区間別の表と降車1件1行の CSV | `--until 20`、`--periods 1-7,8-10,11-20`、`--csv` |
| [production_timeline.py](../scripts/production_timeline.py) | 手番×兵種の実生産（局間平均、全局同一なら `=`）と累積の部隊数・生産額 | `--map`、`--until`、`--side subject\|enemy` |
| [first_divergence.py](../scripts/first_divergence.py) | 2変種の同じ条件の局で、行動履歴が最初に分かれた命令（ラウンド・陣営・命令） | `--base`、`--cand`、`--map` |
| [sweep_common.py](../scripts/sweep_common.py) | 上の共通部品（読込検証、subject の側、odd-r 距離、マスターデータの兵種分類） | — |

## 2. リポジトリの評価・分析スクリプト

「未追跡」は作業環境にだけあるファイル。無ければ同じ処理をこのスキルのスクリプトで代用する。

| スクリプト | 用途 | 管理 |
|---|---|---|
| `scripts/run_matchup_sweep.py` | 複数変種（バイナリ＋環境変数）× マップ × seed × 先後を1つのキューで並列対戦 | 追跡 |
| `scripts/eval_matchup.py` | 1変種の対戦と記録形式の定義（`collect_round_metrics`、決着時の盤面の扱い） | 追跡 |
| `scripts/run_branch_sim.py` ＋ `engine/tests/branch_sim.rs` | ログの途中盤面から両軍AIで数ラウンド進める。`--from 1` で初期盤面から通しで回す | 追跡 |
| `scripts/compare_branch_sim.py` | 分岐結果と実対局を指定ラウンド・地域の指標で比べる | 追跡 |
| `scripts/convert_human_log.py` | 人間 JSONL を分岐シミュレーター入力の `seed0.json` に変換（最終ランのみ、積載・破壊を反映） | 追跡 |
| `scripts/analyze_battle_log.py` | 人間 JSONL の概観 | 追跡 |
| `scripts/artillery_destination/` | map_20 人間ログの砲台運搬の解析（降ろし先の当たり、分岐での比較、`heavy_hits.py` で中戦車・重自走砲への射撃数）。`README.md` に手順 | 追跡 |
| `scripts/route_posture/` | 進軍路判断・生産分割の解析と、人間の購入を固定する分岐の一括実行（`runs.sh`、`make_forced_purchases.py`）。`README.md` に手順 | 追跡 |
| `scripts/compare_action_histories.py` | 2変種の全行動履歴・状態契約の厳密な同一性検査 | 未追跡 |
| `scripts/summarize_artillery_logistics.py` | 砲台の生産・降車・射撃と前線の進み具合（マスターデータで兵種分類） | 未追跡 |
| `scripts/analyze_capital_route_trace.py` | 首都攻略DAGの手番別スナップショットの表示 | 未追跡 |
| `.rulesync/skills/openwars-ai-improvement-cycle/scripts/compare_benchmarks.py` | seed 別の勝敗表（条件ディレクトリを渡す） | 追跡 |

## 3. 診断用の環境変数（スイープは `--env 変種:KEY=1`、分岐はそのまま環境変数）

| 変数 | 出力 | 何が分かるか |
|---|---|---|
| `OPENWARS_FRONT_FORCE_DIAG` | `FRONT-FORCE {json}` | 前線生産の判断（主戦場、遊休砲台、中心の購入、貯金、補充、前衛の予定地と充足） |
| `OPENWARS_FERRY_DROP_DIAG` | `FERRY-FOOT …`、`GUN-SCREEN …`、`FERRY-VACATE …` | 砲台運搬の行き先・保留・降車理由（`intercept`=前衛ができる前の処理、`kept`/`new-foot`=前衛の足元）と前衛の派遣 |
| `OPENWARS_CONCENTRATE_DEBUG` | `ROUTE_POSTURE …` | 進軍路の配分案（主攻 `chosen`、要衝、残敵） |
| `OPENWARS_TACTIC_DEBUG` | `TACTIC P… at=… target=… mission=…` | 部隊ごとの戦術目標と任務（大量に出る） |
| `OPENWARS_WAIT_PROBE=1` ＋ `_PRINT`、`_TURNS=8-14`、`_PLAYERS=1`、`_UNITS=<id,…>`、`_TYPES` | `WAITPROBE {json}` | 指定部隊の候補評価（`score_parts` の内訳、選ばれた移動先）。絞り込みが不正なら何も出さない |
| `OPENWARS_ACTION_LOG`、`OPENWARS_GUN_GUARD_DIAG`、`OPENWARS_GUN_TURN_DIAG` | 行動層・砲の守り役 | どの層が命令を出したか |
| `OPENWARS_TRACE_AI_STEPS` | サーバー stderr（`logs/servers/`） | スイープで手順を対局ログと照合する |

ほかの変数は `grep -rhoE 'OPENWARS_[A-Z0-9_]+' engine/src | sort -u` で探す。試験スイッチ（`OPENWARS_V4_FRONT_FORCE` は**存在するだけで有効**、`=0` でも有効になる。`OPENWARS_FERRY_FOOT_PLAN` は `0` 以外で有効）は挙動を変えるので、比較の両側で揃える。

## 4. 分岐シミュレーターの環境変数（`engine/tests/branch_sim.rs`）

`BRANCH_LOG`（入力 seed JSON）、`BRANCH_FROM`（1なら初期盤面から）、`BRANCH_TURNS`、`BRANCH_WARMUP`（記憶を温める手番数。途中から始めるなら `--warmup <from-1>`）、`BRANCH_MAP`、`BRANCH_PLAYER`（V4 の側。相手は V200）、`BRANCH_SEED`、`BRANCH_OUT`、`BRANCH_FORCED_PURCHASES`（購入一覧 JSON）、`BRANCH_FORCED_PLAYERS`（固定する側、既定 `1,2`）。

実行ファイルは `cargo test --release -p engine --test branch_sim --no-run --message-format=json` の `executable` を別名で固定して使う。`target/release/deps` の古い `branch_sim-*.exe` を推測で使わない。メモリを食うので1本ずつ実行する。
