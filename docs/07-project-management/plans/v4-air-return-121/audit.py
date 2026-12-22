"""observe.patch 適用版の games/<変種> を引数に、V4の墜落・空港利用を集計する。"""
import json
import sys
from collections import Counter, defaultdict
from pathlib import Path


def distance(a, b):
    # エンジンの odd-r 座標をキューブ座標に変換する。
    x, y = a
    u, v = b
    q, r = x - y // 2 - u + v // 2, y - v
    return max(abs(q), abs(r), abs(q + r))


def planes(obs, side):
    # ID・陣営・兵種・x・y・残燃料・最大燃料・HP・航空・搭載中
    return {u[0]: u for u in obs['units'] if u[1] == side and u[7] > 0 and u[8] and not u[9]}


def ports(obs, side):
    return {(x, y) for x, y, owner in obs['ports'] if owner == side}


def classify(timeline, side, turn, uid, row, counts):
    # 最後に自軍空港へ距離上は帰れた手番を探す。敵・経路・占有を無視した楽観的な下限。
    move = {'軽戦闘機': 8, '重戦闘機': 9, '爆撃機': 7, '戦闘ヘリ': 5, '輸送ヘリ': 7}
    for t in range(turn, 0, -1):
        steps = timeline.get((t, side))
        if not steps:
            continue
        u = planes(steps[0], side).get(uid)
        if not u:
            break
        speed = move[u[2]]
        daily = 2 if 'ヘリ' in u[2] else 5
        def reachable(obs, unit, spent):
            for p in ports(obs, side):
                d = distance(unit[3:5], p)
                if not d or unit[5] >= d + daily * ((d - 1) // speed + spent):
                    yield p
        if not list(reachable(steps[0], u, 0)):
            continue
        v = planes(steps[-1], side)[uid]
        if list(reachable(steps[-1], v, 1)):
            counts['later_change'] += 1
            return
        # 位置が変わった直前の観測。変化しない命令を省略しても占有状況は変わらない。
        prev = steps[0]
        for s in steps[1:]:
            if planes(s, side)[uid][3:5] != u[3:5]:
                break
            prev = s
        occupied = {tuple(a[3:5]) for a in prev['units'] if a[7] and not a[9]}
        free = any(p not in occupied and distance(u[3:5], p) <= speed for p in reachable(prev, u, 0))
        drop = any(e['type'] == 'unit_unloaded' and e['turn'] == t and e['transport_id'] == uid for e in row['invasion_events'])
        label = 'drop' if drop else 'stay' if u[3:5] == v[3:5] else 'move'
        counts['loss_' + label] += 1
        if free:
            counts['free_' + label] += 1
        # 静止して帰投余地を失い、隣の自軍空港に満タンの味方機が残った事例を抽出する。
        if label == 'stay':
            for other, a in planes(steps[0], side).items():
                p = tuple(a[3:5])
                b = planes(steps[-1], side).get(other)
                if (p in ports(steps[0], side) and distance(p, u[3:5]) == 1
                        and b and a[3:5] == b[3:5] and a[5] == a[6]):
                    counts['full_neighbor'] += 1
                    print('隣接', row['p1'], row['p2'], t, u[:6], a[:6])
                    break
        return t
    counts['unknown'] += 1


def audit(path, counts):
    row, = json.loads(path.read_text(encoding='utf8'))['results']
    assert not row.get('error'), path
    side = 1 if '_V4-V200_' in path.parent.name else 2
    timeline = defaultdict(list)
    kinds = {}
    aircraft = {'戦闘ヘリ', '輸送ヘリ', '軽戦闘機', '重戦闘機', '爆撃機'}
    for e in row['invasion_events']:
        if e['type'] == 'unit_produced':
            kinds[e['unit_id']] = e['unit_type']
            if e['player_id'] == side and e['unit_type'] in aircraft:
                counts['built'] += 1
        if e['type'] == 'unit_attacked' and e['attacker_player_id'] == side and e['attacker_unit_type'] in aircraft:
            counts['attack'] += 1
        if e['type'] == 'unit_unloaded' and e['player_id'] == side:
            if kinds.get(e['transport_id']) == '輸送ヘリ':
                counts['drop'] += 1
            elif e['transport_id'] not in kinds:
                counts['unknown_transport'] += 1
        if e['type'] == 'air121':
            timeline[e['turn'], e['player_id']].append(e)
    assert len(timeline) == len(row['action_history']) > 0, path
    counts['games'] += 1
    for (turn, player), steps in timeline.items():
        start, end = steps[0], steps[-1]
        assert start['step'] == 0
        if player == 2:
            # ここから次のP1開始まで攻撃命令はない。終局で後続観測がなければ保留。
            after = timeline.get((turn + 1, 1))
            for uid, u in planes(end, side).items():
                if u[5] or any(p[:2] == u[3:5] for p in end['ports']):
                    continue
                if not after:
                    counts['censored'] += 1
                    continue
                assert uid not in planes(after[0], side), (path, turn, u)
                counts['crash'] += 1
                counts[u[2]] += 1
                classify(timeline, side, turn, uid, row, counts)
                own = ports(end, side)
                occupied = {tuple(v[3:5]): v[2] for v in end['units'] if v[7] and not v[9]}
                print('墜落', path.parent.name, path.stem, turn, u[:6], [(p, distance(p, u[3:5]), occupied.get(p)) for p in sorted(own)])
        if player != side:
            continue
        before, final = planes(start, side), planes(end, side)
        own = ports(start, side)
        for uid, u in before.items():
            pos = tuple(u[3:5])
            v = final.get(uid)
            if pos in own:
                prev = timeline.get((turn - 1, side))
                prior = planes(prev[-1], side).get(uid) if prev else None
                if prior and prior[3:5] == u[3:5] and prior[5] < u[5]:
                    counts['refuel'] += 1
                    if v and v[3:5] != u[3:5]:
                        counts['depart'] += 1
                if v and u[5] == u[6] and v[3:5] == u[3:5]:
                    counts['full_stay'] += 1
            elif v and v[3:5] == u[3:5] and any(distance(pos, p) == 1 for p in own):
                # 停止は任務遂行を含み得る。待機理由を推定しない。
                counts['adjacent_static'] += 1
                if u[5] <= (2 if 'ヘリ' in u[2] else 5):
                    counts['adjacent_critical'] += 1


if __name__ == '__main__':
    groups = defaultdict(Counter)
    for file in sorted(Path(sys.argv[1]).glob('*/seed*.json')):
        counts = Counter()
        audit(file, counts)
        print('局別', file.parent.name, file.stem, counts['crash'])
        groups[file.parent.name].update(counts)
    assert groups
    for key, values in groups.items():
        print(key, dict(values))
    print('合計', dict(sum(groups.values(), Counter())))
