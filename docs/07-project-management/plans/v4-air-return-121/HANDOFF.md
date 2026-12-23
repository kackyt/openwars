# 引き継ぎ：#121 CP1 航空機の帰投期限

2026-12-22 12:51 / `feat/v4-air-return-121` / 実装 `de4a228`。ユーザー指示でここで区切る。push・PRなし。ルートの未追跡 HANDOFF.md は別件。

## 目的・現在地

- [調査](../v4-air-return-121.md) → [CP1計画](cp1.md)。V4の燃料切れを防ぎつつ航空支援・輸送を遅らせない。CP1は診断だけ。命令変更なし。CP2は予約・退去順の影実行、CP3から行動反映。既存施設で能力不足と判明するまで空母の生産・護衛（#109）は保留。
- `engine/src/ai/v4/air_return/mod.rs` の `estimate(board: &ReturnBoard, flight: Flight) -> ReturnEstimate` は現在の占有・ZOC固定で移動費と日次消費を評価。`shadow.rs` の `trace_start` と `trace_command` が `OPENWARS_TRACE_AIR_RETURN=1` 時だけ `AIR_RETURN` JSONをstderr出力。`Occupied` は味方占有を仮に解けば届くという意味で、実際に退去できる保証はない。
- レビュー反映後：`cargo test` 1566成功・0失敗・26 ignored（新規Rust 8件）、`cargo fmt --all -- --check`、`cargo clippy --all-targets --all-features -- -D warnings` 成功。Cargo自体は既存のengineのanyhow未使用警告あり。`python -B -m unittest scripts.test_matchup_runner` 6件、同ディレクトリの `test_compare_shadow.py` 4件成功。

## CP1 は完了、次は CP2 の判断

2026-12-22。最終照合を再実行し、[結果](cp1-result.md)にまとめた。診断ON/OFF・基準版の命令列は18/18一致。命令を帰投に替える効果は[分岐比較](branch-result.md)で測った（1手番で着陸できる Wait は有効、3手番以上の帰投は無効、Attack は損得の比較が必要）。1手番で着陸できる Wait の差し替えは実装し、[18局で確認](wait-return-result.md)した（着陸・給油・任務復帰は増加、盤面の差は不明）。輸送ヘリの降車は、帰投に替えずに往復の燃料を確保する方式で実装し、7マップで[確認](drop-refuel-result.md)した（墜落はほぼ半減、輸送は減らない。給油が生産圏内の空港の枠を使う）。CP2は影実行まで終えた（[結果](cp2-result.md)）。圏外の空港を優先する案は序盤に使える場面がほとんど無く、代わりに満タンの輸送ヘリが生産できる空港に居座る場面が多い。どける規則を実装するかはユーザー判断。その後、燃料切れの墜落の原因を[特定](crash-cause-result.md)した（輸送ヘリは、近くの空港が塞がると燃料の届かない空港へ飛ぶ。戦闘機類は、帰れるのに帰る命令が無い）。前線空港を塞ぐ地上部隊は修正し、輸送ヘリには「帰れる機体を帰れなくする命令は出さない」規則を実装した（`air_return/keep_return.rs`）。残りは戦闘機類の帰投。前回の `.tmp/air121-cp1/` は照合に使っていない。

## 失敗した方法と注意点

- 初期ランナーは新フラグのみだとstderrを破棄。修正済み。サーバーは複数局を扱うため `on-*.stderr.index` とT1のTurn行で分ける。比較に使う変種名は `on`。
- 初期版は搭乗時に輸送機がもう一度動けると誤認。`engine/src/systems/transport.rs:224-233` により両方行動済み。BoardとNoOrderは別。連続降車もHasMovedを見る。敵占有・満載だけではCoordinateにしない。日次前0のCrashAtUpdateと日次消費後0を区別。
- `timely` はCP0の楽観的な距離下限を最後に満たした手番での警告（すでに不可を含む）。救済数ではない。古い満席警告が解消済みの場合を除くため、その手番自体で判定。`loss` は選択直前に帰投可能で実行後は不可、`last` は待てる回数0、`occupied` は味方占有の仮解除、`unavailable` はそれ以外。対照の `later_refuel` は手番開始時Errの後に開始燃料が増えた機体で、終局生存・同じ空港の解放を直接示さない。
- 代表局はmap_18後手seed1輸送ヘリ4294967358のT8とT10のDrop、map_3後手seed1 T45戦闘ヘリ8589934677とT47軽戦闘機12884901966。件数と実例を照合し、次段階はユーザー判断。独立レビュー済み。無関係な未追跡ファイルは触らない。
