# map_42 人間ログ比較の診断スクリプト

`HANDOFF.md`（リポジトリ直下）の作業で使った診断用スクリプト。AI の挙動は変えない。

## 前提

- 作業ディレクトリ（例: `.tmp/annihilation/`）で実行する。スクリプトは次のファイル・ディレクトリを作業ディレクトリから相対パスで読む。
  - `battle_map42_v200_vs_human.jsonl`: 人間ログ（Google ドライブ `openwars/map_42/`）
  - `human-branch/seed0.json`: `human_to_sweep.py` の出力（人間戦の各ラウンドの終わりの盤面）
  - `human-branch/p2start.json`: `human_p2start.py` の出力（人間戦の P2 手番開始の盤面）
  - 対局ログは `sweep_rec.py` の出力（`<out>/games/<変種>/map_42_V200-V4_r0/seed*.json`）
- 購入列 `purchases.json` を AI に強制する機能（`OPENWARS_FORCED_PURCHASES`）は廃止した。これを使う `eval_production_branches.py`、`reverse_turn/reverse_turn.py`、`reverse_turn/enemy_turn.py` は廃止（実行すると終了する。復元はコミット履歴から）。
- 他のスクリプトは同じディレクトリの `breakthrough.py` を import する。

## 主なスクリプト

| ファイル | 役割 |
|---|---|
| `breakthrough.py` | engine と同じ移動規則（ZOC 停止・敵マス通過不可・合流・輸送車への搭載）の到達計算と、乱数補正なしの期待ダメージ。サーバーの `get_reachable_tiles` と 1022/1022 一致を確認済み。ファイル自体は「局所突破の見逃し」の 3 分類も出す |
| `sweep_rec.py` | `scripts/run_matchup_sweep.py` を、各手番の開始盤面（`start_units`）と P2 の到達マスを `action_history` に記録する形で動かすラッパー（引数は `run_matchup_sweep.py` と同じ） |
| `human_to_sweep.py` | 人間ログ → branch_sim 形式（各ラウンドの終わり、イベント再生） |
| `human_p2start.py` | 人間ログ → `v4_turn_probe` 用（P2 手番開始時のスナップショット） |
| `version_summary.py` | 版ごとの主要指標（拠点・攻撃・撃破・歩兵・損耗・敵残存・思考時間）を同じ数え方で 1 表に |
| `probe_table.py` | `engine/tests/v4_turn_probe.rs` の結果（人間と同じ盤面から 1 手番）を人間の結果と並べる |
| `line_vulnerability.py` | 自手番の終わりの盤面から、次の敵手番に森で倒される自軍の数を予測し実際と比べる。射点の競合を無視した版と、二部マッチングで制約した版を併記する |
| `target_criteria.py` | 人間の攻撃ごとに、標的の採点（価格×HP・撃破優先・脅威の減少など）が人間の選択を 1 位にする割合 |
| `firepower.py` | T7〜T11 の兵種別の攻撃・与HP・撃破（人間側は攻撃した時点の兵種で数える） |
| `rocket_usage.py` | ロケットの手番ごとの使われ方 |
| `compare_runs.py`, `loss_summary.py` | 2 つの 12 局の比較、損耗・陣地線の集計 |
| `capture_*.py` | 占領割当の試算（敵なしの簡易モデル） |

## 注意

- `line_vulnerability.py` は作業ディレクトリから `python -X utf8 ../../scripts/map42_analysis/line_vulnerability.py [AIのseed*.jsonが入ったディレクトリ]` で実行する。引数を省くと人間戦だけ集計する。人間戦の実損耗は `battle_map42_v200_vs_human.jsonl` の直後の敵手番に出た `UnitDestroyed` から数え、次の P2 スナップショットの ID 消失と一致することも確認する。射点割当は同じ空きマスを複数の敵が使えない静的な近似であり、敵の実際の行動列を再現するものではない。

- 人間ログのユニット ID（`entity_index`）は、部隊が消えると別の部隊に再利用される。兵種・陣営・生死を ID だけで引くと取り違える。
- `infantry_attacks.py` は、同じ手番に間接部隊が先に与えたダメージを標的の HP に反映していない（撃破率を低く、標的 HP を高く数える）。
  正しい値は `version_summary.py` の集計を使う。
- `probe_run.py`（`engine/tests/v200_production_probe.rs` を回す）の結果は、AI 戦 60 手番中 24 手番しか実際の生産数と一致せず、因果の確認には使えなかった。

## `wip/`

試して戻した変更のパッチ（`git apply` 用。作成時のコミットに対する差分）と、そのとき追加したファイル。
内容と結果は `HANDOFF.md` の Failed Approaches を参照。
今回の射点割当、保持役との連携攻撃、支援射撃先行の試験も、それぞれ
`softening-tile-matching-wip.patch`、`line-finisher-chip-wip.patch`、
`early-softening-line-chip-wip.patch` に保存した。結果は `HANDOFF.md` の「続き」を参照。

- `reverse_turn/`: 逆順1手番比較の集計・盤面生成スクリプト。実行側の `reverse_turn.py` / `enemy_turn.py` は購入列強制と試験スイッチに依存していたため廃止。説明は `reverse_turn/README.md`。
