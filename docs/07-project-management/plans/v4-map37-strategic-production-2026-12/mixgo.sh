#!/usr/bin/env bash
# 中立拠点を取り終えた後の購入を、指定した資金の配分だけで決めて対戦させる（mix_probe.patch を当てたバイナリ用）。
# 使い方（リポジトリ直下）: MIX_ROOT=.tmp/mix bash <このファイル> <出力名> <seed,...> '<変種>=<前半の配分>:<後半の配分>' ...
#   配分は G(砲台) S(重自走砲) B(戦艦) R(装甲車) I(軽歩兵) M(重歩兵) T(補給輸送車) を「記号-重み」で / 区切りに並べる。
#   前半は25手番目まで。バイナリは $MIX_ROOT/mix.exe に置く。
set -eu
root=${MIX_ROOT:-.tmp/mix}; name=$1; seeds=$2; shift 2; args=()
for spec in "$@"; do
  v=${spec%%=*}; r=${spec#*=}
  args+=(--variant "$v=$root/mix.exe" --env "$v:OPENWARS_X_MIX1=${r%%:*}" --env "$v:OPENWARS_X_MIX2=${r#*:}")
  echo "$v 前半 ${r%%:*} 後半 ${r#*:}"
done
python -X utf8 scripts/run_matchup_sweep.py "${args[@]}" --map map_37 --p1 V4 --p2 V200 --player-order both \
  --seeds "$seeds" --games 1 --repeats 1 --max-turns 60 --grid-type hex --jobs 8 --out-dir "$root/$name" | tail -1
