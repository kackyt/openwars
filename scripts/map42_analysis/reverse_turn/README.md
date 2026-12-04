# map_42 後攻の逆順1手番比較

人間戦（V200 対 人間）の各手番の P2 開始盤面から、人間の命令の再生結果と V4 の1手番の結果を seed ごとに比べる診断用スクリプト群。

呼び出し先の診断テストは `engine/tests/v4_turn_probe.rs`、`engine/tests/enemy_turn_probe.rs`、`engine/tests/support/human_turn_replay.rs`。戦闘ルール（撃破する攻撃にも反撃が来る、ダメージは基礎＋0〜10）はリポジトリの規約「ゲームの戦闘ルール」を参照。
