"""1段目の続き: rollout_oracle.py（前線の計画を人間ログの実現値で与える）に、ユーザーの判断基準を
1つずつ入れて、人間と同じ所へ降ろせるかを測る。

判断基準（HANDOFF.md「ユーザーの判断基準」）と、ここでの入れ方:
- 3（決めて、前衛を動かしてから据える）:
  - commit: 行き先は一度決めたら、前衛に取られる見込みがある間は持ち続ける（毎手番選び直さない）。
    止まる・降ろすマスの占有は手番の終わりの盤面で見る（前衛を先に動かしてから降ろすので）。
  - feet: 行き先は「決める手番の初めに前衛が立っているマス」を先に選ぶ。前衛がそこを空けるまで待つ（C）。
- C（待つ）: 行き先が前衛にまだ空けられていなければ、隣で止まって待つ（commit・feet の結果として起きる）。
- B（散らす）spread: 前衛が次の手番に進むマスには降ろさない（砲台と輸送車で戦車の行き場を塞がない）。
- A（方面）sector: 山の上の歩兵は前線を作る敵に数えない（中央の山の歩兵は砲台で1体ずつ片付ければよい）。
- 先送りの条件 gate（2026-12-08 のユーザー指摘）: 今の手番に降ろせる候補があるのに、先の候補を選ぶのは
  「決める手番の敵の位置で、その候補の射程に中戦車・重自走砲が入る」ときだけ。
  （「1手番遅らせて3歩くらい進むなら非合理ではない。ただし中戦車や重自走砲が射程に収まっていることが前提」）
- 前の上限 safe: 1手番で倒される位置（site_features.features の損害の近似が砲台のHP 100 以上）には降ろさない。
  Rust の can_safely_emplace と同じ線。（判断基準1「砲台が着く前に取られず、撃ち続けられる所」）

それ以外の変更（データから。ユーザー未了承）:
- tol: 降ろし先と計画上の前衛との距離の上限。rollout_oracle.py は 1。人間の降ろし先は前衛から 1〜2
  （15回中 6回が 2）なので 2 にする。
- order: 候補の並べ方。'最も前' は rollout_oracle.py と同じ（敵首都に最も近い候補）。'早さ' は
  「着いて撃ち始められる手番が早い候補 → その中で最も前」（前の上限「撃ち続けられる所」の読み替え）。

前線の計画は rollout_oracle.py と同じく「人間の手番 τ を終えた盤面で、敵から2マス以内に居る自軍の直接攻撃部隊」。
方面（輸送車から敵首都への経路の帯、ROUTE_DETOUR）は rollout_oracle.py の仕組みをそのまま使う。
`--detour N`（N<0 で帯なし）で変える。既定は 3。

使い方（リポジトリ直下から）:
    python -X utf8 scripts/artillery_destination/rollout_criteria.py            # 基準を1つずつ足した表
    python -X utf8 scripts/artillery_destination/rollout_criteria.py -v         # 運搬ごとの経過も出す
    python -X utf8 scripts/artillery_destination/rollout_criteria.py --all-detours
"""
import os as _os, sys as _sys
HERE = _os.path.dirname(_os.path.abspath(__file__))
if HERE not in _sys.path:
    _sys.path.insert(0, HERE)
import math
exec(open(_os.path.join(HERE, 'rollout_oracle.py'), encoding='utf8').read().split("import itertools")[0])
from site_features import EN, features

DEFAULT = dict(tol=1, commit=False, feet=False, spread=False, sector=False, order='最も前', gate=False, safe=False)
OPT = dict(DEFAULT)
INF = ('軽歩兵', '重歩兵')
# 前衛が行き先を空けるのを待つ上限（手番）。commit の「まだ取られる見込みがあるか」にも使う
HORIZON = 6


def _reset():
    _end.clear(); _front.clear(); _sd.clear(); _next_direct.clear(); _threat.clear()


def counts_as_front_enemy(u):
    """A: 山の上の歩兵は前線を作る敵に数えない。"""
    if not OPT['sector']:
        return True
    return not (u['t'] in INF and terrain(u['p']) == '山')


def end_of_turn(tau):
    """rollout_oracle.end_of_turn を A に対応させて置き換える（同じ名前空間なので own_direct_at 等もこれを使う）。"""
    key = (tau, frozenset(EXCLUDE))
    if key in _end:
        return _end[key]
    s = snaps.get((tau + 1, 1))
    if not s:
        _end[key] = None
        return None
    units_ = [u for u in s['units'] if u['entity_index'] not in EXCLUDE]
    direct = [(u['x'], u['y']) for u in units_ if u['player'] == 2 and EN[u['unit_type']] not in NONDIRECT]
    enemy = [(u['x'], u['y']) for u in units_ if u['player'] == 1
             and counts_as_front_enemy(dict(t=EN[u['unit_type']], p=(u['x'], u['y'])))]
    if FRONT_ONLY:
        direct = [d for d in direct if any(dist(d, e) <= 2 for e in enemy)]
    occ = {(u['x'], u['y']) for u in units_}
    _end[key] = (direct, occ)
    return _end[key]


def behind_planned_front(D, tau):
    """D が計画上の前衛から tol マス以内で、近くの前衛より前に出ない。"""
    F = own_direct_at(min(tau, LAST)) or []
    tol = OPT['tol']
    near = [u for u in F if dist(D, u) <= tol]
    if not near:
        return False
    near2 = [u for u in F if dist(D, u) <= tol + 1]
    return hq.get(D, 999) >= min(hq.get(u, 999) for u in near2)


_next_direct = {}


def direct_next(tau):
    """手番 tau の次の人間の手番を終えたときの、自軍の直接攻撃部隊の位置（B: 前衛が次に進むマス）。"""
    if tau in _next_direct:
        return _next_direct[tau]
    s = snaps.get((tau + 2, 1))
    r = set()
    if s:
        r = {(u['x'], u['y']) for u in s['units'] if u['player'] == 2 and EN[u['unit_type']] not in NONDIRECT
             and u['entity_index'] not in EXCLUDE}
    _next_direct[tau] = r
    return r


_threat = {}


def threat_at(D, tau):
    """人間の手番 tau を終えた盤面で D に置いた砲台が、次の敵手番に受ける損害の近似（HP 100 が全損）。"""
    key = (D, tau, frozenset(EXCLUDE))
    if key in _threat:
        return _threat[key]
    s = snaps.get((tau + 1, 1))
    v = 0
    if s:
        us = [dict(p=(u['x'], u['y']), t=EN[u['unit_type']], hp=u['hp'], pl=u['player'])
              for u in s['units'] if u['entity_index'] not in EXCLUDE]
        en = [u for u in us if u['pl'] == 1]
        if en:
            v = features(D, en, [u for u in us if u['pl'] == 2], {u['p'] for u in us})['dmg']
    _threat[key] = v
    return v


def site_ok(D, tau):
    """手番 tau に D へ降ろしてよいか（計画上の前線の後ろで空いている。B なら前衛が次に使うマスを除く。
    safe なら1手番で倒される位置を除く）。"""
    if not (behind_planned_front(D, tau) and free_at_end(D, tau)):
        return False
    if OPT['spread'] and D in direct_next(tau):
        return False
    if OPT['safe'] and threat_at(D, tau) >= 100:
        return False
    return True


def heavy_in_range_now(D, enemies):
    """決める手番の敵の位置で、D の射程に中戦車・重自走砲が居るか。"""
    return any(e['t'] in HEAVY and RMIN <= dist(D, e['p']) <= RMAX for e in enemies)


def feet(t):
    """手番 t の初め（＝手番 t-1 を終えた盤面）に前衛（敵から2マス以内の直接攻撃部隊）が立っているマス。"""
    return set(own_direct_at(t - 1) or [])


def arrive_cost(truck, occ_enemy, occ_block):
    """輸送車が各マスの隣へ着く移動コスト（敵のマスは通れない）。"""
    far = reach(truck, '補給輸送車', 5 * 12, occ_enemy)
    adj = {}
    for c, d in far.items():
        for n in nbrs(c):
            # commit では着く手番に空いているかを site_ok（free_at_end）で見るので、今の占有では除かない
            if gun_ok(n) and n not in occ_enemy and (OPT['commit'] or n not in occ_block):
                adj[n] = min(adj.get(n, 10 ** 6), d)
    return adj


def choose_site(enemies, truck, t, occ_enemy, occ_block):
    """行き先 D を選ぶ。戻り値 (key, D, k)。k は輸送車が D の隣へ着くまでの手番。"""
    adj = arrive_cost(truck, occ_enemy, occ_block)
    fo = reach(truck, '補給輸送車', 10 ** 6, set())
    base = hq.get(truck, 999)
    ft = feet(t) if OPT['feet'] else set()
    cands = []
    for D, c in adj.items():
        if ROUTE_DETOUR is not None and fo.get(D, 10 ** 6) + hq.get(D, 10 ** 6) - base > ROUTE_DETOUR:
            continue
        k = 0 if c <= 5 else math.ceil((c - 5) / 5)
        # 前衛の足元は、前衛が空けるまで待つ前提で HORIZON 手番先まで見る。それ以外は着く手番に降ろせること
        last = t + k + (HORIZON if D in ft else 0)
        taus = [tau for tau in range(t + k, last + 1) if site_ok(D, tau)]
        if not taus:
            continue
        if OPT['order'] == '早さ':
            key = (D in ft, -k, -hq.get(D, 999)) + heavy_key(D, enemies)
        else:
            key = (D in ft, -hq.get(D, 999)) + heavy_key(D, enemies) + (-k,)
        cands.append((key, D, k, taus[0]))
    if not cands:
        return None
    if OPT['gate'] and any(x[3] == t for x in cands):
        # 今降ろせる候補があるなら、先へ送る候補は中戦車・重自走砲が射程に入るものだけ
        cands = [x for x in cands if x[3] == t or heavy_in_range_now(x[1], enemies)]
    key, D, k, _ = max(cands, key=lambda x: x[0])
    return key, D, k


def still_valid(D, t):
    """決めた行き先が、今から HORIZON 手番以内のどこかで降ろせるようになるか（なるなら持ち続けて待つ）。"""
    return any(site_ok(D, tau) for tau in range(t, min(t + HORIZON, LAST) + 1))


def rollout_criteria(gun, lt, ut, tr, drop, extra=6):
    EXCLUDE.clear(); EXCLUDE.update({gun, tr}); _reset()
    s1 = snaps.get((lt + 1, 2)); u1 = {x['entity_index']: x for x in s1['units']}
    truck = (u1[tr]['x'], u1[tr]['y']); log = []
    plan = None
    for t in range(lt + 1, ut + extra + 1):
        snap = snaps.get((t, 2))
        if not snap:
            break
        pos = board_at(t, ev.index(snap) + 1)
        for k in (tr, gun):
            pos.pop(k, None)
        enemies = [u for u in pos.values() if u['pl'] == 1]
        occ = {u['p'] for u in pos.values() if not u['loaded'] and not (u['pl'] == 2 and u['t'] not in NONDIRECT)}
        occ_all = {u['p'] for u in pos.values() if not u['loaded']}
        occ_enemy = {e['p'] for e in enemies}
        direct = [u for u in pos.values() if u['pl'] == 2 and not u['loaded'] and u['t'] not in NONDIRECT]
        contact = any(dist(o['p'], e['p']) <= 2 for o in direct for e in enemies if counts_as_front_enemy(e))
        if OPT['commit']:
            # 3: 前衛を先に動かしてから降ろす。止まる・降ろすマスの占有は手番の終わりの盤面で見る
            e = end_of_turn(t)
            if e:
                occ_all = set(e[1])
                occ = set(e[1])
        r = reach(truck, '補給輸送車', 5, occ_enemy)
        stops = [c for c in r if c == truck or c not in occ_all]
        drops = {}
        for st in stops:
            for n in nbrs(st):
                # 降ろせないのは輸送車が止まるマスだけ（輸送車が動けば、手番の初めに居たマスにも降ろせる）
                if gun_ok(n) and n not in occ and n != st and (n != truck or st != truck):
                    drops.setdefault(n, st)
        if not contact and plan is None:
            # 接触前は rollout_oracle.py と同じ（迎え撃つ要衝 model_target）
            target = model_target(pos, truck)
            if target is None:
                log.append((t, truck, None, '待つ')); continue
            near = [c for c in drops if dist(c, target) <= 1]
            if near:
                cell = max(near, key=lambda c: ((c == target), (c in PR)) + heavy_key(c, enemies))
                log.append((t, truck, target, f'降ろす{cell}')); return cell, t, log
            togo = reach(target, '補給輸送車', 10 ** 6, occ_enemy - {target})
            truck = min(stops, key=lambda c: (togo.get(c, 999), r[c])); log.append((t, truck, target, '進む(迎撃)'))
            continue
        # 行き先を決める（commit なら、決めた行き先がまだ有効な間は持ち続ける）
        if not (OPT['commit'] and plan is not None and still_valid(plan, t)):
            best = choose_site(enemies, truck, t, occ_enemy, occ - occ_enemy)
            if best is None:
                log.append((t, truck, None, '待つ')); continue
            plan = best[1]
        D = plan
        near = [c for c in drops if dist(c, D) <= 1 and site_ok(c, t)]
        if near:
            cell = max(near, key=lambda c: heavy_key(c, enemies) + ((c in PR), -dist(c, D)))
            log.append((t, truck, D, f'降ろす{cell}')); return cell, t, log
        togo = reach(D, '補給輸送車', 10 ** 6, occ_enemy - {D})
        nt = min(stops, key=lambda c: (togo.get(c, 999), r.get(c, 0)))
        log.append((t, nt, D, '待つ(前衛が未着)' if nt == truck else '進む'))
        truck = nt
    return None, None, log


def run(label, verbose=False, **opt):
    OPT.clear(); OPT.update(DEFAULT); OPT.update(opt)
    res, lines = [], []
    for gun, lt, ut, tr, drop in trips:
        cell, t, log = rollout_criteria(gun, lt, ut, tr, drop)
        d = dist(cell, drop) if cell else None
        res.append((d, (t - ut) if t else None))
        lines.append(f"gun{gun} 積むT{lt}: 人間 T{ut}{drop}／式 {'T' + str(t) + str(cell) if cell else '降ろさず'} 距離{d} 手番差{(t - ut) if t else '-'}  経過:{' '.join(f'T{x[0]}{x[3]}' for x in log)}")
    n1 = sum(1 for d, _ in res if d is not None and d <= 1)
    n1t = sum(1 for d, dt in res if d is not None and d <= 1 and dt is not None and abs(dt) <= 1)
    n2 = sum(1 for d, _ in res if d is not None and d <= 2)
    print(f"===== {label}: 1マス以内 {n1}/{len(res)}（うち手番差±1以内 {n1t}）  2マス以内 {n2}/{len(res)}")
    if verbose:
        for l in lines:
            print('  ' + l)
    return res


STEPS = [
    ('基準なし（rollout_oracle の「最も前」と同じ）', dict()),
    ('tol=2', dict(tol=2)),
    ('tol=2 +3（決めたら持ち続ける）', dict(tol=2, commit=True)),
    ('tol=2 +3 +B（前衛が次に進むマスに降ろさない）', dict(tol=2, commit=True, spread=True)),
    ('tol=2 +3 +B 早さ順', dict(tol=2, commit=True, spread=True, order='早さ')),
    ('tol=2 +3 +B 早さ順 +前衛の足元', dict(tol=2, commit=True, spread=True, order='早さ', feet=True)),
    ('tol=2 +3 +B 早さ順 +前衛の足元 +A（山の歩兵を除く）', dict(tol=2, commit=True, spread=True, order='早さ', feet=True, sector=True)),
    ('＋先送りは中戦車・重自走砲が射程に入る候補だけ（ユーザー指摘）', dict(tol=2, commit=True, spread=True, order='早さ', feet=True, sector=True, gate=True)),
    ('＋1手番で倒される位置に降ろさない', dict(tol=2, commit=True, spread=True, order='早さ', feet=True, sector=True, gate=True, safe=True)),
    ('（参考）最後の行から B を外す', dict(tol=2, commit=True, order='早さ', feet=True, sector=True, gate=True, safe=True)),
    ('（参考）最後の行から A を外す', dict(tol=2, commit=True, spread=True, order='早さ', feet=True, gate=True, safe=True)),
]

if __name__ == '__main__':
    V = '-v' in _sys.argv
    if '--all-detours' in _sys.argv:
        detours = [2, 3, None]
    elif '--detour' in _sys.argv:
        n = int(_sys.argv[_sys.argv.index('--detour') + 1])
        detours = [None if n < 0 else n]
    else:
        detours = [3]
    for ROUTE_DETOUR in detours:
        print('方面=経路の帯 迂回≤', ROUTE_DETOUR)
        for label, opt in STEPS:
            run(label, V and opt is STEPS[-3][1], **opt)
