# AI の調査ツール

通常の `cargo test` ではビルドしない。調査するときだけ `ai-probes` を有効にする。
各ツールの入力は同名の Rust ファイル冒頭と環境変数の読み取り箇所を参照する。

```sh
cargo build --release -p engine --features ai-probes --examples
PROBE_LOG=game.json PROBE_TURN=12 cargo run --release -p engine --features ai-probes --example v4_turn_probe
```

## 対局ログからの再開

次のスクリプトは対象の example を release ビルドして起動する。どちらも `--bin` でビルド済みの実行ファイルを指定できる。

```sh
python scripts/run_branch_sim.py --logs seed1.json --map map_20 --from 10 --turns 8 --out-dir results
python scripts/run_assault_probe.py --log seed1.json --map map_20 --from 10 --player 2 --turns 3 --out assault.json
```

攻勢の比較では `--plans baseline,advance` のように案を絞れる。引数はそれぞれ
`ASSAULT_LOG`、`ASSAULT_MAP`、`ASSAULT_FROM`、`ASSAULT_PLAYER`、`ASSAULT_TURNS`、`ASSAULT_OUT`、`ASSAULT_PLANS` でも指定できる。

## V4 の手番の調査

人間の命令を再生するときは `PROBE_LOG` と `HUMAN_LOG` を設定し、次を実行する。

```sh
cargo run --release -p engine --features ai-probes --example v4_turn_probe -- human_turn_replay
```

手番内の依存関係を検証する4件は、対局ログを必要とするため手動で実行する。
`PROBE_LOG` を設定し、必要な V4 の試験スイッチは `support/v4_dependency_probe.rs` を参照する。

```sh
cargo test --release -p engine --features ai-probes --example v4_turn_probe -- --ignored
```
