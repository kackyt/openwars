# map_42 後攻の逆順1手番比較（実行側は廃止）

人間戦（V200 対 人間）の各手番の P2 開始盤面から、人間の命令の再生結果と V4 の1手番の結果を seed ごとに比べる診断用スクリプト群。

実行側の `reverse_turn.py` と `enemy_turn.py` は、購入列の強制（`OPENWARS_FORCED_PURCHASES` / `OPENWARS_FORCED_PLAYER`）と V4 の試験スイッチ（`OPENWARS_V4_*`）に依存していた。実験コードの一本化で engine から削除したため、両スクリプトは動かない（実行すると終了する）。必要ならコミット履歴（一本化の直前）から読む。

`human_boards.py`、`fg_boards.py`、`rounds_table.py`、`loss_causes.py` などは、人間ログや過去の出力ファイルを読む集計用で、AI の挙動は変えない。呼び出し先の診断テストは `engine/tests/v4_turn_probe.rs`、`engine/tests/enemy_turn_probe.rs`、`engine/tests/support/human_turn_replay.rs`。戦闘ルール（撃破する攻撃にも反撃が来る、ダメージは基礎＋0〜10）はリポジトリの規約「ゲームの戦闘ルール」を参照。
