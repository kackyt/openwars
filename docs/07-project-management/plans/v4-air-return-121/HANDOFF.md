# 引き継ぎ：#121 CP1 航空機の帰投期限

2026-12-22 12:51 / `feat/v4-air-return-121` / 実装 `de4a228`。ユーザー指示でここで区切る。push・PRなし。ルートの未追跡 HANDOFF.md は別件。

## 目的・現在地

- [調査](../v4-air-return-121.md) → [CP1計画](cp1.md)。V4の燃料切れを防ぎつつ航空支援・輸送を遅らせない。CP1は診断だけ。命令変更なし。CP2は予約・退去順の影実行、CP3から行動反映。既存施設で能力不足と判明するまで空母の生産・護衛（#109）は保留。
- `engine/src/ai/v4/air_return/mod.rs` の `estimate(board: &ReturnBoard, flight: Flight) -> ReturnEstimate` は現在の占有・ZOC固定で移動費と日次消費を評価。`shadow.rs` の `trace_start` と `trace_command` が `OPENWARS_TRACE_AIR_RETURN=1` 時だけ `AIR_RETURN` JSONをstderr出力。`Occupied` は味方占有を仮に解けば届くという意味で、実際に退去できる保証はない。
- レビュー反映後：`cargo test` 1566成功・0失敗・26 ignored（新規Rust 8件）、`cargo fmt --all -- --check`、`cargo clippy --all-targets --all-features -- -D warnings` 成功。Cargo自体は既存のengineのanyhow未使用警告あり。`python -B -m unittest scripts.test_matchup_runner` 6件、同ディレクトリの `test_compare_shadow.py` 4件成功。

## 再開時の確認

最終固定バイナリ `.tmp/air121-cp1/cp1.exe` SHA-256 `8226ee59e8b98c99da878ee234bb01152d92ebe00aa34b5ab03c001617eef447`。最終対戦タスクはユーザーまたはアプリによる停止。`verified/games` にON/OFF各18件のJSONがあるが、正常終了・同値性・最終集計は未確認。`verified-on.json`、`verified-off.json`、`verified.txt` は未生成。再開時は対戦をやり直さず、まず保存済みJSONとログを下記コマンドで照合する。中間版の `matches`、`trace`、`final` は採用しない。次のコマンドはリポジトリルートのGit Bashから。`.tmp` はローカルのみ。

```bash
d=.tmp/air121-cp1
for v in on off; do python -X utf8 scripts/compare_action_histories.py .tmp/air121-cp0/base-run/games/base "$d/verified/games/$v" --expected-games 18 || break; done
python -B -X utf8 docs/07-project-management/plans/v4-air-return-121/compare_shadow.py .tmp/air121-cp0/fixed-run/games/fixed "$d/verified"
```

両方18/18一致を必須とする。欠落時のみ新しい出力先で `python -X utf8 scripts/run_matchup_sweep.py --variant on=$d/cp1.exe --variant off=$d/cp1.exe --env on:OPENWARS_TRACE_AIR_RETURN=1 --map map_18,map_3,map_40 --p1 V4 --p2 V200 --player-order both --seeds 1,2,3 --games 1 --repeats 1 --max-turns 50 --grid-type hex --jobs 8 --out-dir "$d/resume"`。CP0の固定観測版がない場合は親資料のobserve.patchを基準コミット別作業ツリーで使用。`scripts/compare_action_histories.py` は元からローカル未追跡。

## 失敗した方法と注意点

- 初期ランナーは新フラグのみだとstderrを破棄。修正済み。サーバーは複数局を扱うため `on-*.stderr.index` とT1のTurn行で分ける。比較に使う変種名は `on`。
- 初期版は搭乗時に輸送機がもう一度動けると誤認。`engine/src/systems/transport.rs:224-233` により両方行動済み。BoardとNoOrderは別。連続降車もHasMovedを見る。敵占有・満載だけではCoordinateにしない。日次前0のCrashAtUpdateと日次消費後0を区別。
- `timely` はCP0の楽観的な距離下限を最後に満たした手番での警告（すでに不可を含む）。救済数ではない。古い満席警告が解消済みの場合を除くため、その手番自体で判定。`loss` は選択直前に帰投可能で実行後は不可、`last` は待てる回数0、`occupied` は味方占有の仮解除、`unavailable` はそれ以外。対照の `later_refuel` は手番開始時Errの後に開始燃料が増えた機体で、終局生存・同じ空港の解放を直接示さない。
- 代表局はmap_18後手seed1輸送ヘリ4294967358のT8とT10のDrop、map_3後手seed1 T45戦闘ヘリ8589934677とT47軽戦闘機12884901966。件数と実例を照合し、次段階はユーザー判断。独立レビュー済み。無関係な未追跡ファイルは触らない。
