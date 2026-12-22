"""CP2の影実行（cp2-probe.patch の air_probe）の集計。

使い方: python3 cp2_summary.py DIR
DIR/shadow/ : 現行版の影実行   p_{map}_{P1}-{P2}_{seed}.jsonl
DIR/before/ : 変更前の版の影実行（同じ名前、10ラウンドまで）
DIR/fwd/    : 先まで進めた分岐 {map}_{P1}-{P2}_{seed}_T{手番}.jsonl
区間は「マップ×先後」を単位にした再標本。序盤は乱数を替えてもほぼ同じ展開になるため。
"""
import glob
import json
import os
import random
import re
import sys
from collections import Counter, defaultdict

MAPS = ["map_3", "map_18", "map_4", "map_9", "map_16", "map_34", "map_46", "map_40"]
FIGHTERS = ("戦闘ヘリ", "軽戦闘機", "重戦闘機", "爆撃機")
HELI = "輸送ヘリ"


def load(pattern):
    """{対局名: (本体の行, 分岐した子の行)}"""
    games = {}
    for path in sorted(glob.glob(pattern)):
        with open(path, encoding="utf-8") as file:
            rows = [json.loads(line) for line in file]
        if rows and rows[-1].get("main"):
            games[os.path.basename(path).removeprefix("p_")[:-6]] = (rows[-1], rows[:-1])
    return games


def cluster(name):
    return re.sub(r"_\d(_T\d+)?$", "", name)


def interval(values, n=4000):
    """{単位: [値]} の平均と95%区間"""
    keys, rng = list(values), random.Random(1)

    def mean(sample):
        return sum(sum(values[k]) for k in sample) / max(1, sum(len(values[k]) for k in sample))

    draws = sorted(mean(rng.choices(keys, k=len(keys))) for _ in range(n))
    return mean(keys), draws[int(n * 0.025)], draws[int(n * 0.975)]


def show(values, form):
    mean, low, high = interval(values)
    return f"{mean:{form}} [{low:{form}}〜{high:{form}}]"


def reason(site):
    """生産圏内の空港を塞ぐ航空機の、塞いでいる理由"""
    start = site.get("start")
    if not start or start["type"] != HELI:
        return "戦闘機類"
    if start["pos"] != site["now"]["pos"]:
        return "ヘリ着陸"
    full = start["fuel"] == start["max"] and start["hp"] == 100 and start["ammo"]
    return "ヘリ居座り" if full else "ヘリ回復中"


def sites(log, low, high):
    for turn in log:
        if "sites" in turn and low <= turn["turn"] <= high:
            for site in turn["sites"]:
                yield turn, site


def production(games, low, high):
    """影実行：同じ手番の生産が、案（arm）でどれだけ変わるか"""
    turns = sum("sites" in t and low <= t["turn"] <= high for m, _ in games.values() for t in m["log"])
    blocked = Counter(reason(s) for m, _ in games.values() for _, s in sites(m["log"], low, high) if s["by"] == "航空機")
    print(f"\n{low}〜{high}ラウンド 手番{turns} 塞ぐ理由{dict(blocked)}")
    for arm in ("alt", "idle", "clear"):
        diff, more = [], defaultdict(lambda: defaultdict(list))
        for name, (_, rows) in games.items():
            by_turn = defaultdict(dict)
            for row in rows:
                if low <= row["turn"] <= high:
                    by_turn[row["turn"]][row["arm"]] = row["made"]
            total = [0, 0, 0]
            for made in by_turn.values():
                if arm not in made:
                    continue
                change = [
                    sum(f(u) for u in made[arm]) - sum(f(u) for u in made["base"])
                    for f in (lambda u: u[2], lambda u: u[1] in FIGHTERS, lambda u: u[1] == HELI)
                ]
                diff.append(change[0])
                total = [a + b for a, b in zip(total, change)]
            for key, value in zip(("額", "戦闘機類", "輸送ヘリ"), total):
                more[key][cluster(name)].append(value)
        print(f"  {arm:5} 該当{len(diff)}手番 増{sum(d > 0 for d in diff)}同{sum(d == 0 for d in diff)}減{sum(d < 0 for d in diff)}"
              f" 1局あたり 生産額{show(more['額'], '+,.0f')} 戦闘機類{show(more['戦闘機類'], '+.2f')} 輸送ヘリ{show(more['輸送ヘリ'], '+.2f')}")


def before_after(before, after):
    """最初の10ラウンドの、変更前後の空港の塞がり方と生産"""

    def row(name, main):
        me, out = (1 if "_V4-" in name else 2), Counter()
        for _, site in sites(main["log"], 1, 10):
            if site["by"] == "航空機":
                out["塞ぐ"] += 1
                out[reason(site)] += 1
        for turn, player, actions in main["actions"]:
            for action in actions if turn <= 10 and player == me else ():
                kind = re.search(r"ProduceUnitCommand.*unit_type: (\w+)", action)
                if kind and re.search("Bcopters|Fighter|Bomber", kind[1]):
                    out["戦闘機類の生産"] += 1
                out["輸送ヘリの生産"] += bool(kind and kind[1] == "TransportHelicopter")
        snap = next((s for s in main["snaps"] if s["turn"] == 11), main["snaps"][-1])
        net = [snap["value"][p] + snap["funds"][p - 1] for p in (1, 2)]
        out["純資産差"] = net[me - 1] - net[2 - me]
        out["拠点差"] = snap["props"][me] - snap["props"][3 - me]
        return out

    names = [n for n in after if n in before]
    old = {n: row(n, before[n][0]) for n in names}
    new = {n: row(n, after[n][0]) for n in names}
    print(f"\n変更前→変更後（最初の10ラウンド、{len(names)}局、1局あたり）")
    for key in ("塞ぐ", "ヘリ着陸", "ヘリ居座り", "戦闘機類の生産", "輸送ヘリの生産", "拠点差", "純資産差"):
        diff = defaultdict(list)
        for n in names:
            diff[cluster(n)].append(new[n][key] - old[n][key])
        each = " ".join(
            f"{m}:{sum(old[n][key] for n in g) / len(g):.1f}→{sum(new[n][key] for n in g) / len(g):.1f}"
            for m in MAPS if (g := [n for n in names if n.startswith(m + "_")]))
        print(f"  {key} 差{show(diff, '+,.2f')} | {each}")


def forward(games):
    """分岐して先まで進めたときの、元のままとの差（分岐した手番ごとに乱数の平均どうしを比べる）"""

    def measure(row, ahead):
        me = row["player"]
        snap = next((s for s in row["snaps"] if s["turn"] == row["turn"] + ahead), row["snaps"][-1])
        net = [snap["value"][p] + snap["funds"][p - 1] for p in (1, 2)]
        return net[me - 1] - net[2 - me], snap["props"][me] - snap["props"][3 - me], snap["air"][me]

    print("\n分岐して進めた差（元のままとの差）")
    for arm in ("idle", "alt"):
        for ahead in (2, 4, 6, 8):
            out = [defaultdict(list) for _ in range(3)]
            for name, (_, rows) in games.items():
                a = [measure(r, ahead) for r in rows if r["arm"] == arm]
                b = [measure(r, ahead) for r in rows if r["arm"] == "base"]
                if a:
                    for i, store in enumerate(out):
                        store[cluster(name)].append(sum(x[i] for x in a) / len(a) - sum(x[i] for x in b) / len(b))
            net = [x for v in out[0].values() for x in v]
            if net:
                print(f"  {arm:4} +{ahead}ラウンド {len(net)}手番 純資産差{show(out[0], '+,.0f')} 良{sum(x > 0 for x in net)}悪{sum(x < 0 for x in net)}"
                      f" 拠点差{show(out[1], '+.2f')} 自軍航空機{show(out[2], '+.2f')}")


if __name__ == "__main__":
    root = sys.argv[1]
    shadow = load(f"{root}/shadow/p_*.jsonl")
    for low, high in ((1, 10), (11, 20), (21, 30)):
        production(shadow, low, high)
    before_after(load(f"{root}/before/p_*.jsonl"), shadow)
    forward(load(f"{root}/fwd/*_T*.jsonl"))
