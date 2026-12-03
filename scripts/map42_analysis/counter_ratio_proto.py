"""生産の比率を「占領の需要 → 敵構成への対抗 → 残り」で出す試作（診断用・エンジンは変えない）。

人間戦ログ（battle_map42_v200_vs_human.jsonl）の P2 手番開始盤面ごとに、次の順で購入を出し、
人間の実際の購入（UnitProduced）と並べる。

1. 占領の需要: 未所有で敵が乗っていない拠点のうち、自軍の占領役が敵の占領役より遅れずに着ける拠点を数え、
   既存の占領役（歩兵）を近い順に割り当てた残りを、空き地上施設の新しい軽歩兵で埋める。
   到着は「ヘックス距離 ÷ 移動力」の切り上げ（地形コストは見ない近似）。新規生産は1手番遅れて動く。
2. 敵構成への対抗: 敵の兵種ごとの価値（価格×HP/100）を数え、自軍の既存部隊の価値を、
   各部隊が最も効率よく対抗できる敵の兵種に割り当てて差し引く。足りない価値が大きい敵の兵種から、
   価格あたりの交換効率（与える価値 − 受ける反撃の価値）÷ 価格 が最も高い兵種を1体ずつ買う。
3. 残り: 資金と空き施設が残っても埋めない（人間は貯めている）。残額を表示する。

ダメージはダメージ表の基礎値（最良の武器）に +5 した見積もり（`evaluate_attack_exchange` と同じ）。
反撃は、攻撃側が直接攻撃で、相手が反撃できるときだけ、攻撃後の相手の HP で計算する。
"""

from __future__ import annotations

import collections
import csv
import json
import math
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import measure_v4_production as m  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
MD = ROOT / "engine" / "src" / "resources" / "master_data"

# 生産の対象外（艦船・輸送・補給・固定砲台）
EXCLUDE = {"Battleship", "Carrier", "Lander", "SupplyTruck", "TransportHelicopter", "Artillery"}


def load_units():
    """兵種ごとの価格・移動力・移動タイプ・武器を読む。"""
    units = {}
    with open(MD / "unit.csv", encoding="utf-8") as f:
        for row in csv.DictReader(f):
            en = m.UNIT_JA_TO_EN.get(row["名前"].strip())
            if not en:
                continue
            units[en] = dict(
                cost=int(row["コスト"]),
                move=int(row["移動力"]),
                mtype=row["移動タイプ"].strip(),
                weapons=[w.strip() for w in (row["武器1"], row["武器2"]) if w and w.strip()],
            )
    return units


def load_weapons():
    """武器ごとの射程と、相手の兵種（英語名）ごとの基礎ダメージを読む。"""
    weapons = {}
    with open(MD / "weapon.csv", encoding="utf-8") as f:
        rows = list(csv.reader(f))
    head = rows[0]
    for r in rows[1:]:
        if not r or not r[0]:
            continue
        dmg = {}
        for col, val in zip(head[5:], r[5:]):
            en = m.UNIT_JA_TO_EN.get(col.strip())
            if en and val.strip() not in ("", "-"):
                dmg[en] = int(val)
        weapons[r[0].strip()] = dict(rmin=int(r[3]), rmax=int(r[4]), dmg=dmg)
    return weapons


UNITS = load_units()
WEAPONS = load_weapons()


def best_dmg(att: str, dfn: str) -> tuple[int, bool]:
    """攻撃側の最良の武器での基礎ダメージ（+5 の見積もり）と、その武器が間接攻撃か。"""
    best = (0, False)
    for w in UNITS[att]["weapons"]:
        d = WEAPONS.get(w, {}).get("dmg", {}).get(dfn)
        if d:
            best = max(best, (min(100, d + 5), WEAPONS[w]["rmin"] > 1))
    return best


def can_counter(dfn: str, att: str) -> int:
    """防御側が隣接の攻撃者に返せる反撃の基礎ダメージ（間接専用なら 0）。"""
    best = 0
    for w in UNITS[dfn]["weapons"]:
        wp = WEAPONS.get(w, {})
        if wp.get("rmin", 1) == 1 and wp.get("dmg", {}).get(att):
            best = max(best, min(100, wp["dmg"][att] + 5))
    return best


def exchange_eff(our: str, enemy: str, enemy_hp: int = 100) -> float:
    """自軍の兵種 our が敵の兵種 enemy を1回攻撃したときの (与える価値 − 受ける反撃の価値) ÷ 自軍の価格。"""
    d, indirect = best_dmg(our, enemy)
    if d == 0:
        return 0.0
    dealt = min(d, enemy_hp)
    gain = dealt * UNITS[enemy]["cost"] / 100
    loss = 0.0
    if not indirect:
        post = max(0, enemy_hp - dealt)
        loss = can_counter(enemy, our) * post / 100 * UNITS[our]["cost"] / 100
    return (gain - loss) / UNITS[our]["cost"]


def is_air(t: str) -> bool:
    return UNITS[t]["mtype"] == "航空"


def turns_to(dist: int, move: int, delay: int = 0) -> int:
    return delay + max(1, math.ceil(dist / max(1, move)))


def plan(state: dict, facilities: dict) -> tuple[list[tuple[str, tuple[int, int], str]], int, dict]:
    """1手番分の購入案 [(兵種, 施設, 理由)] と残額、内訳を返す。"""
    me, en = 2, 1
    funds = state["funds"]
    units = state["units"]
    owned = {(p["x"], p["y"]) for p in state["properties"] if p["owner"] == me}
    # 手番中に部隊が動いてから生産するので、自軍部隊が乗っている施設も空くものとみなす（敵が乗っている施設は除く）
    enemy_on = {(u["x"], u["y"]) for u in units if u["player"] != me}
    free = [f for f in facilities if f in owned and f not in enemy_on]
    free_ground = [f for f in free if facilities[f] in m.GROUND_FACILITY_TYPES]
    free_air = [f for f in free if facilities[f] in m.AIR_FACILITY_TYPES]
    buys = []

    # --- 1. 占領の需要 ---
    enemy_pos = {(u["x"], u["y"]) for u in units if u["player"] == en}
    open_props = [(p["x"], p["y"]) for p in state["properties"]
                  if p["owner"] != me and (p["x"], p["y"]) not in enemy_pos]
    my_caps = [u for u in units if u["player"] == me and u["unit_type"] in ("Infantry", "Mech")]
    en_caps = [u for u in units if u["player"] == en and u["unit_type"] in ("Infantry", "Mech")]
    en_facs = [(p["x"], p["y"]) for p in state["properties"] if p["owner"] == en and (p["x"], p["y"]) in facilities_all_p1]

    def enemy_eta(p):
        cands = [turns_to(m.hex_distance(p, (u["x"], u["y"])), UNITS[u["unit_type"]]["move"]) for u in en_caps]
        cands += [turns_to(m.hex_distance(p, f), 3, 1) for f in en_facs]
        return min(cands) if cands else 99

    need = []
    used_caps = set()
    for p in sorted(open_props, key=lambda p: min([m.hex_distance(p, f) for f in free_ground] or [99])):
        e_eta = enemy_eta(p)
        # 既存の占領役で間に合うか（近い順）
        best = None
        for i, u in enumerate(my_caps):
            if i in used_caps:
                continue
            eta = 0 if (u["x"], u["y"]) == p else turns_to(m.hex_distance(p, (u["x"], u["y"])), UNITS[u["unit_type"]]["move"])
            if eta <= e_eta and (best is None or eta < best[0]):
                best = (eta, i)
        if best:
            used_caps.add(best[1])
            continue
        # 新しい軽歩兵で間に合うか
        new_eta = min([turns_to(m.hex_distance(p, f), 3, 1) for f in free_ground] or [99])
        if new_eta <= e_eta:
            need.append(p)
    for p in need:
        if funds < UNITS["Infantry"]["cost"] or not free_ground:
            break
        f = min(free_ground, key=lambda f: m.hex_distance(p, f))
        free_ground.remove(f)
        funds -= UNITS["Infantry"]["cost"]
        buys.append(("Infantry", f, f"占領{p}"))

    # --- 2. 敵構成への対抗 ---
    enemy_value = collections.Counter()
    for u in units:
        if u["player"] == en and u["unit_type"] in UNITS:
            enemy_value[u["unit_type"]] += UNITS[u["unit_type"]]["cost"] * u["hp"] / 100
    covered = collections.Counter()
    for i, u in enumerate(units):
        if u["player"] != me or u["unit_type"] not in UNITS:
            continue
        effs = [(exchange_eff(u["unit_type"], e), e) for e in enemy_value]
        effs = [x for x in effs if x[0] > 0]
        if effs:
            covered[max(effs)[1]] += UNITS[u["unit_type"]]["cost"] * u["hp"] / 100
    for b, _, _ in buys:
        effs = [(exchange_eff(b, e), e) for e in enemy_value]
        effs = [x for x in effs if x[0] > 0]
        if effs:
            covered[max(effs)[1]] += UNITS[b]["cost"]
    deficit = {e: enemy_value[e] - covered[e] for e in enemy_value}
    producible = [t for t in UNITS if t not in EXCLUDE and UNITS[t]["mtype"] != "艦船"]
    while True:
        order = sorted((d, e) for e, d in deficit.items() if d > 0)
        if not order:
            break
        bought = False
        for d, e in reversed(order):
            cands = []
            for t in producible:
                facs = free_air if is_air(t) else free_ground
                if not facs or UNITS[t]["cost"] > funds:
                    continue
                eff = exchange_eff(t, e)
                if eff > 0:
                    cands.append((eff, -UNITS[t]["cost"], t))
            if not cands:
                continue
            _, _, t = max(cands)
            facs = free_air if is_air(t) else free_ground
            f = facs.pop(0)
            funds -= UNITS[t]["cost"]
            deficit[e] -= UNITS[t]["cost"]
            buys.append((t, f, f"対抗{e}"))
            bought = True
            break
        if not bought:
            break
    info = dict(enemy_value={k: round(v) for k, v in enemy_value.items()},
                deficit_left={k: round(v) for k, v in deficit.items() if v > 0},
                capture_need=len(need))
    return buys, funds, info


def human_states(path: Path):
    """人間ログから P2 手番開始の盤面と、その手番の人間の購入を取り出す。"""
    states = {}
    produced = collections.defaultdict(list)
    for line in open(path, encoding="utf-8"):
        d = json.loads(line)
        if d["event"] == "TurnSnapshot" and d["player"] == 2:
            funds = dict(d["players_funds"])[2]
            units = [dict(player=u["player"], unit_type=u["unit_type"], hp=u["hp"], x=u["x"], y=u["y"])
                     for u in d["units"]]
            states[d["turn"]] = dict(funds=funds, units=units, properties=d["properties"])
        elif d["event"] == "UnitProduced" and d["player"] == 2:
            produced[d["turn"]].append(d["unit_type"])
    return states, produced


def p1_facilities() -> set:
    """P1 首都から 3 マス以内の生産施設（敵の新規生産の到着見積もり用）。"""
    out = set()
    p1_capital = (5, 11)
    with open(m.MAP42_CSV, encoding="utf-8") as f:
        for y, line in enumerate(f):
            for x, cell in enumerate(line.strip().split(",")):
                if not cell.strip():
                    continue
                t = m.LANDSCAPE_ID_TO_TYPE.get(int(cell) % 100)
                if t in m.GROUND_FACILITY_TYPES and m.hex_distance((x, y), p1_capital) <= 3:
                    out.add((x, y))
    return out


facilities_all_p1 = p1_facilities()


def fmt(c: collections.Counter) -> str:
    return " ".join(f"{k}×{v}" for k, v in c.most_common())


def main():
    facilities = m.load_map42_facilities()
    states, produced = human_states(ROOT / "battle_map42_v200_vs_human.jsonl")
    for t in sorted(states):
        buys, left, info = plan(states[t], facilities)
        print(f"T{t} 資金 {states[t]['funds']:,}")
        print(f"  人間: {fmt(collections.Counter(produced[t]))}")
        print(f"  試作: {fmt(collections.Counter(b[0] for b in buys))}  残 {left:,}  占領需要 {info['capture_need']}")
        print(f"        理由: {', '.join(r for _, _, r in buys)}")
        print(f"        敵の価値: {info['enemy_value']}  残った不足: {info['deficit_left']}")


if __name__ == "__main__":
    main()
