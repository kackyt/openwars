"""v4_turn_probe の結果（人間と同じ盤面から 1 手番）を人間の結果と並べる（診断用）。引数: 名前=ディレクトリ ..."""
import json, glob, statistics as st, sys
H = json.load(open("human-branch/seed0.json"))["results"][0]["strategic_history"]
Hend = {h["turn"]: sum(1 for u in h["units"] if u["player_id"] == 1) for h in H}
Hend[14] = 0
cols = [a.split("=") for a in sys.argv[1:]]
print("手番 | 人間 | " + " | ".join(c[0] for c in cols))
tot = [0.0] * len(cols)
for T in range(5, 15):
    vals = []
    for i, (_, d) in enumerate(cols):
        v = [json.loads(open(f).read()[6:])["enemies_after"] for f in glob.glob(f"{d}/t{T}_s*.txt") if open(f).read().startswith("PROBE")]
        m = st.mean(v) if v else float("nan")
        tot[i] += m - Hend[T]
        vals.append(f"{m:.1f}（{m - Hend[T]:+.1f}）")
    print(f"T{T} | {Hend[T]} | " + " | ".join(vals))
print("差の合計 | | " + " | ".join(f"{x:+.1f}" for x in tot))
