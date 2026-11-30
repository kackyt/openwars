# map_42 後攻の逆順1手番比較

`reverse_turn.py` は、人間戦（V200 対 人間）の各手番の P2 開始盤面から、次の2つを seed ごとに比べる。

- 人間がその手番に出した命令を、seed だけ替えて再生した結果
- V4 の各試験版に、同じ盤面で1手番だけ指させた結果

入力は人間ログ `battle_map42_v200_vs_human.jsonl` だけ。Google ドライブ `openwars/map_42/` にあり、リポジトリには置かない。購入列と P2 開始盤面は、このスクリプトが人間ログから作る。

```bash
python -X utf8 scripts/map42_analysis/reverse_turn/reverse_turn.py all --human-log <人間ログ> --work .tmp/rt
python -X utf8 scripts/map42_analysis/reverse_turn/reverse_turn.py survivors --work .tmp/rt --variants off,ivkA --turns 8,7
python -X utf8 scripts/map42_analysis/reverse_turn/reverse_turn.py v4 --work .tmp/rt --variant ivkA --turns 8 --seeds 1 --trace
```

- 試験版のスイッチの組は `VARIANTS`、全試験版に共通の基準スイッチは `BASE_SWITCHES` にある。
- 実行のたびに `OPENWARS_*` と `PROBE_*` の環境変数をすべて消してから設定する。
- 表の「人間との差の合計」は、各手番の「seed 平均の敵残存 − 人間の再生の seed 平均」の和。負なら人間より良い。
- 呼び出す診断テストは `engine/tests/v4_turn_probe.rs`（`v4_turn_probe`）と `engine/tests/support/human_turn_replay.rs`（`human_turn_replay::human_turn_replay`）。
- 戦闘ルール（撃破する攻撃にも反撃が来る、ダメージは基礎＋0〜10）はリポジトリの規約「ゲームの戦闘ルール」を参照。
