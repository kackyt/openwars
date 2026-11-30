# map_42 後攻・人間購入列を固定する例

`6c6ddeb` の実験条件。通常のV4の推奨設定ではない。対象コミットで各スイッチの読み取り箇所を確認し、元実験の `summary.json` の `metadata.variants` と照合する。人間のイベントJSONLと、AIに注文を渡す購入列JSONは別物。

```bash
# Windows / Git Bash、リポジトリ直下
set -e
mkdir -p .tmp
out=$(mktemp -d .tmp/map42-replay-XXXXXX)
plan=.tmp/lean/hold-line-jit-t12/purchases.json
test -s "$plan"
p=$(cygpath -am "$plan")
cargo build --release -p mcp-server
cp target/release/mcp-server.exe "$out/head.exe"
git rev-parse HEAD > "$out/commit.txt"
sha256sum "$out/head.exe" "$plan" > "$out/inputs.sha256"
python -X utf8 scripts/run_matchup_sweep.py --variant "head=$out/head.exe" \
  --env head:OPENWARS_UNIFIED_PRODUCTION=1 --env head:OPENWARS_V4_FORCE_LINE_HOLD=1 \
  --env head:OPENWARS_PRODUCTION_BLOCK_TRIAL=1 --env head:OPENWARS_V4_HOLD_HOME_CAPTURES_ONLY=1 \
  --env head:OPENWARS_V4_CAPTURE_NEAREST_FRONT_FIRST=1 --env head:OPENWARS_V4_KEY_TERRAIN_PLAN=1 \
  --env "head:OPENWARS_FORCED_PURCHASES=$p" --env head:OPENWARS_FORCED_PLAYER=2 \
  --map map_42 --p1 V4 --p2 V200 --player-order swapped --grid-type hex --max-turns 14 \
  --seeds 1,2,3,4,5,6,7,8,9,10,11,12 --jobs 8 --out-dir "$out"
```

購入列がなければ通常生産のまま続行しない。`battle_map42_v200_vs_human.jsonl` のP2 `UnitProduced` を手番ごとにまとめ、キーを手番文字列、値を発行順の `[x,y,unit_type]` の列として保存し、元実験と照合する。指定施設が使えないと代替施設に振り替わり、資金不足なら購入は不成立になる。実際の兵種・数・座標をログで確認する。

基準の読み方：このコミット・条件の既測12局は全局 `P2_Win_MaxTurns`。敵残存平均はT11終了25.4、T14終了17.6。人間の正本はT14に敵0。別コミットの合否閾値にはしない。差が出たらまずビルドと入力を点検し、次に最初の行動差を追う。
