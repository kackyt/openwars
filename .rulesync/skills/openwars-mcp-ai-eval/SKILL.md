---
name: openwars-mcp-ai-eval
description: OpenWars AI の対戦を再現し、単一バイナリの評価、変種のペア比較、行動同値検査、途中盤面からの分岐A/Bを実行する。勝率・敵残存・思考時間の計測、人間購入列の強制試験に使う。対局中の判断理由は openwars-battle-analyzer で調べる。
---
# 同条件で対戦を測る

## 評価の契約

- 評価対象、相手、実際の先後、マップ、地形トポロジー、seed、上限、成功指標を決める。`--p1` は評価対象（subject）。`--p1 V4 --p2 V200 --player-order swapped` の盤上は **P1=V200、P2=V4**。`both` は局数が倍になる。
- 標準は **`--jobs 8`、異なるseed各1局**。問題局面の短い再現→同じseed集合での多局比較の順に進める。同一seedの3回反復は定型にしない。非決定性自体を測る必要がある場合だけ目的・予算を相談する。
- `git rev-parse HEAD`、未コミット差分、親環境の `OPENWARS_*` を記録する。`cargo build --release -p mcp-server` の成功後、バイナリを別名で固定してハッシュを控える。別コミットなら別作業ツリーでビルドする。以前の stash や診断バイナリの機能が現HEADにあるとは限らない。
- 以下はリポジトリ直下のGit Bash例。`bin`、`before`、`after` は固定済み実行ファイル、`out` は新規出力先。既存結果を上書きしない。

## 単体評価・変種比較

単体評価は `eval_matchup.py --mode batch`。スイープは全変種を一つのキューで処理する。どちらもローカルの `mcp-server` を起動し、他の実験のサーバーを終了させる必要はない。

```bash
python -X utf8 scripts/eval_matchup.py --mode batch --mcp-server-bin "$bin" \
  --map map_1 --p1 V4 --p2 V200 --player-order both --seeds 1,2 --games 1 \
  --max-turns 30 --grid-type hex --jobs 8 --output "$out/report.md" --json-output "$out/results.json"
```

```bash
python -X utf8 scripts/run_matchup_sweep.py --variant "base=$before" --variant "candidate=$after" \
  --map map_42 --p1 V4 --p2 V200 --player-order swapped --seeds 1,2,3,4,5,6,7,8,9,10,11,12 \
  --games 1 --repeats 1 --max-turns 14 --grid-type hex --jobs 8 --out-dir "$out"
```

この例は通常生産。AIの実験スイッチ（`OPENWARS_V4_*` など）は常時オンに一本化済みで、環境変数で切り替えない。人間の購入列を強制して再生する機能（`OPENWARS_FORCED_PURCHASES`）も廃止した（旧手順は[廃止の記録](./references/map42-replay.md)）。環境変数は診断用（`OPENWARS_TRACE_*`）だけで、 `--env 変種名:KEY=VALUE` で各変種に指定する。`OPENWARS_TRACE_AI_STEPS=1` を設定した変種は `logs/servers/` の stderr を対局ログと照合できる。

- `summary.json` の `metadata` で条件を照合する。`games/<変種>/<map>_<実P1>-<実P2>_r0/seed<N>.json` の `results[0].error`、件数、`result`、`turns` を確認する。この例は各12局、計24局。未完やエラーを敗戦に換算しない。
- 強さは対応するseedごとの差、平均差、改善/悪化局、外れ値で見る。通常決着と `*_Win_MaxTurns` を分ける。上限勝ちで飽和するなら途中の敵残存・実生産・決着条件を主指標にする。ZOC・収入・拠点・思考時間は目的に応じて併記する。
- 短縮ハッシュの違いは強さの優劣ではない。挙動維持の検査は `python -X utf8 scripts/compare_action_histories.py "$out/games/base" "$out/games/candidate" --expected-games 12 --output "$out/equivalence.json"` で全行動履歴・件数・状態を照合する。seed別の勝敗表には `.rulesync/skills/openwars-ai-improvement-cycle/scripts/compare_benchmarks.py` に各変種の**条件ディレクトリ**を渡す。

## 途中局面を比較する

`run_branch_sim.py` は `mcp-server` ではなく `engine/tests/branch_sim.rs` を使う。各版で `cargo test --release -p engine --test branch_sim --no-run` が表示したテスト実行ファイルを `bins` 配下に別名で保存する。`logs` は元対局の条件ディレクトリ。両枝に**同じログ**・同じ条件を渡す。

```bash
for side in before after; do
  python -X utf8 scripts/run_branch_sim.py --bin "$bins/$side.exe" --logs "$logs" \
    --map map_42 --player 2 --from 9 --turns 2 --warmup 3 --seed 1 --jobs 8 \
    --out-dir "$out/$side" || exit 1
done
python -X utf8 scripts/compare_branch_sim.py --rounds 9,10 \
  "actual=$logs" "before=$out/before" "after=$out/after"
```

- `--player` は実際のV4側。診断・強制生産は両枝へ `--env KEY=VALUE` を追加する（変種名なし）。`--from 9` はT8終了盤面から先攻→後攻と進む。P2手番直前からではない。
- 復元では弾薬・燃料は満タン、対象AIの記憶はウォームアップで近似し、相手の記憶は元対局のものではない。元の失敗が再現するかを先に見る。非再現なら原因を断定しない。
- 順番だけの介入でもウォームアップに効くと、AIの記憶・消費乱数・直前の相手の手まで変わる。同じ `--seed` だけで対照成立とせず、介入直前の盤面・相手の手・乱数状態を照合する。不一致なら局面内の因果検証を止める。
- 局所修正が効いたら、固定した多局対戦で目標と副作用を別々に検証する。報告は実行条件、完了数、出力先、差、反例、未測定範囲を含め、予算を使い切ったら次の判断を仰ぐ。
