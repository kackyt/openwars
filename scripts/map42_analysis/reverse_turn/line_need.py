"""陣地線（森）を守る必要があるかを、盤面から数える（診断用）。

陣地線のマスを守る必要があるのは、そのマスを空けたら次の敵手番に敵の地上部隊が入れるときだけ、
という見方で盤面を調べる。到達は breakthrough.py の移動規則（ZOC・敵マス通過不可、エンジンと一致を確認済み）。
空中部隊は陣地線で止められないので数えない。敵がこの手番に生産した部隊は次の手番に動けないので、盤面の部隊だけを見る。
y=7 の森が陣地線、y<=6 が自陣側（map_42 の診断用の区切り）。

使い方:
  python -X utf8 line_need.py human <人間ログ>          # 人間戦の各手番の終わりの盤面（森のマスごと）
  python -X utf8 line_need.py runs <作業ディレクトリ> <版> [手番の範囲 13-9]   # 1手番診断の手番後の盤面
"""
import json, sys, os
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import breakthrough as b

FOREST = [(x, 7) for x in range(1, 10)]
REAR = {(x, y) for (x, y) in b.terrain if y <= 6}


def ground(u):
    return b.units_md[u["unit_type"]]["移動タイプ"] != "航空"


def enemy_reach(units, cells):
    """units の盤面で、敵（P1）の地上部隊が次の手番に入れるマス（cells のうち）。"""
    occ = {(u["x"], u["y"]): u for u in units}
    got = set()
    for f in units:
        if f["player_id"] == 1 and ground(f):
            got |= {p for p in b.reachable(f, occ) if p in cells}
    return got


def per_cell(units):
    """森の各マス (位置, 自/敵/空き, そのマスだけ空けたら敵が入れるか) と、
    森の自軍を全部どけたときに敵が届く森のマス・自陣のマス。"""
    occ = {(u["x"], u["y"]): u for u in units}
    rows = []
    for c in FOREST:
        o = occ.get(c)
        mine = o is not None and o["player_id"] == 2
        rest = [u for u in units if not (mine and u is o)]
        rows.append((c, "own" if mine else ("foe" if o else "-"), c in enemy_reach(rest, {c})))
    vacated = [u for u in units if not (u["player_id"] == 2 and (u["x"], u["y"]) in FOREST)]
    return rows, enemy_reach(vacated, set(FOREST)), enemy_reach(vacated, REAR)


def human_boards(path):
    snap = {}
    for line in open(path, encoding="utf-8"):
        e = json.loads(line)
        if e["event"] == "TurnSnapshot":
            snap.setdefault((e["turn"], e["player"]), e)
    # P2 の手番 t の終わり = P1 の手番 t+1 の開始の盤面
    for t in sorted({t for t, p in snap if p == 1}):
        if (t, 1) in snap and t - 1 >= 1:
            yield t - 1, [{"unit_id": u["entity_index"], "player_id": u["player"], "x": u["x"], "y": u["y"],
                           "unit_type": b.EN2JA[u["unit_type"]], "hp": u["hp"]} for u in snap[(t, 1)]["units"]]


def probe_board(r):
    return [{"unit_id": i, "player_id": u[0], "x": u[2], "y": u[3], "unit_type": u[1], "hp": u[4]}
            for i, u in enumerate(r["units_after"])]


if __name__ == "__main__":
    if sys.argv[1] == "human":
        for t, units in human_boards(sys.argv[2]):
            rows, forest, rear = per_cell(units)
            cells = " ".join(f"{c[0]}:{'自' if k == 'own' else ('敵' if k == 'foe' else '・')}{'!' if need else ''}"
                             for c, k, need in rows)
            foes = sum(u["player_id"] == 1 and ground(u) for u in units)
            print(f"T{t} 終了 森 x=1..9（!=そのマスだけ空けたら敵が入れる）: {cells} | "
                  f"森を全部空けたら敵が届く 森{len(forest)}・自陣{len(rear)} | 敵の地上部隊 {foes}")
    else:
        work, variant = sys.argv[2], sys.argv[3]
        lo, hi = sorted(int(x) for x in (sys.argv[4] if len(sys.argv) > 4 else "13-9").split("-"))
        for t in range(hi, lo - 1, -1):
            out = {}
            for name, path in (("人間の再生", "human-replay"), (variant, f"runs/{variant}")):
                vals = []
                for s in range(1, 13):
                    _, forest, rear = per_cell(probe_board(json.load(open(f"{work}/{path}/t{t}-s{s}.json", encoding="utf-8"))))
                    vals.append((len(forest), len(rear)))
                out[name] = sorted(set(vals))
            print(f"T{t} 手番後に森を全部空けたら敵が届く (森, 自陣): " + " / ".join(f"{k} {v}" for k, v in out.items()))
