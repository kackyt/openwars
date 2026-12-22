"""CP0の観測版 games/fixed と、CP1のスイープ出力（対局順の索引付き）を照合する。"""
import json
import sys
from collections import Counter, defaultdict
from pathlib import Path

import audit


def validate_turns(actual, expected):
    if not expected or actual != expected:
        raise ValueError(f'手番の欠落または重複: {actual} != {expected}')


def read_logs(root):
    # サーバーは複数局を処理する。各局の開始はV4のT1マーカーで分ける。
    logs = {}
    for index in sorted((root / 'logs/servers').glob('on-*.stderr.index')):
        names = index.read_text(encoding='utf8').splitlines()
        games = []
        with index.with_suffix('.log').open(encoding='utf8') as stream:
            for line in stream:
                if not line.startswith('AIR_RETURN '):
                    continue
                event = json.loads(line[len('AIR_RETURN '):])
                if event['kind'] == 'Turn' and event['turn'] == 1:
                    games.append([])
                games[-1].append(event)
        for name, events in zip(names, games, strict=True):
            if name in logs:
                raise ValueError(f'重複局: {name}')
            logs[name] = events
    return logs


def warned(event):
    if event['kind'] == 'Start':
        now = event['now']
        return 'Err' in now or now['Ok']['wait'] == 0
    return 'Err' in event['next']


def classify_warning(events, deadline):
    # 一時的な満席が解消していたら、その古い警告だけでは検出にしない。
    orders = [e['kind'] for e in events if e['turn'] == deadline and e['kind'] != 'Start']
    current = [e for e in events if e['turn'] == deadline]
    if any(map(warned, current)):
        status = 'timely'
    elif any(warned(e) for e in events if e['turn'] > deadline):
        status = 'late'
    else:
        status = 'miss'
    return status, orders[0] if orders else 'NoOrder'


def crashes(row, side):
    timeline = defaultdict(list)
    for e in row['invasion_events']:
        if e['type'] == 'air121':
            timeline[e['turn'], e['player_id']].append(e)
    for (turn, player), steps in timeline.items():
        after = timeline.get((turn + 1, 1))
        if player != 2 or not after:
            continue
        end = steps[-1]
        alive = audit.planes(after[0], side)
        for uid, u in audit.planes(end, side).items():
            if not u[5] and uid not in alive and not any(p[:2] == u[3:5] for p in end['ports']):
                deadline = audit.classify(timeline, side, turn, uid, row, Counter())
                if deadline is None:
                    raise ValueError(f'CP0の期限なし: {uid}')
                yield uid, u[2], deadline


def opportunity(events):
    # 危険の観測と「今なら帰れる」は異なる。命令直前の結果を手番開始より優先する。
    if any('Ok' in e['now'] and 'Err' in e.get('next', {}) for e in events):
        return 'loss'
    if any(e['now'].get('Ok', {}).get('wait') == 0 for e in events):
        return 'last'
    if any(e['now'].get('Err') == 'Occupied' for e in events):
        return 'occupied'
    return 'unavailable'


def compare(base, root):
    logs = read_logs(root)
    files = {f.relative_to(base).with_suffix('').as_posix(): f for f in base.glob('*/seed*.json')}
    if len(files) != 18 or files.keys() != logs.keys():
        raise ValueError(f'欠局・余分な局: {len(files)}, {files.keys() ^ logs.keys()}')
    groups = defaultdict(Counter)
    for name, path in sorted(files.items()):
        row, = json.loads(path.read_bytes())['results']
        side = 1 if row['p1'] == 'V4' else 2
        by_unit = defaultdict(list)
        turns = []
        for e in logs[name]:
            if e['player'] != side:
                raise ValueError(name)
            if e['kind'] == 'Turn':
                turns.append(e['turn'])
            else:
                by_unit[e['unit']].append(e)
        validate_turns(turns, [a['round'] for a in row['action_history'] if a['player_id'] == side])
        # 開始時の位置・燃料をCP0と照合。索引が同じ長さの別局を指していても検出する。
        starts = {(e['turn'], e['unit']): (e['before']['pos'], e['before']['fuel'])
                  for e in logs[name] if e['kind'] == 'Start'}
        expected = {(e['turn'], uid): (u[3:5], u[5]) for e in row['invasion_events']
                    if e['type'] == 'air121' and e['player_id'] == side and not e['step']
                    for uid, u in audit.planes(e, side).items()}
        if starts != expected:
            raise ValueError(f'{name}: 手番開始時の不一致 {len(starts)} / {len(expected)}')
        for uid, kind, deadline in crashes(row, side):
            events = by_unit[uid]
            status, order = classify_warning(events, deadline)
            current = [e for e in events if e['turn'] == deadline]
            detail = opportunity(current)
            # 期限時点ですでに戻れない場合、以前に帰投可能から不可へ移った命令を探す。
            if detail in ('occupied', 'unavailable') and any(
                    e['turn'] < deadline and opportunity([e]) == 'loss' for e in events):
                groups['control']['prior_loss_' + detail] += 1
            for key in ['total', f'{row["map"]}/P{side}', f'{kind}/P{side}', order]:
                groups[key][status] += 1
                groups[key][detail] += 1
            if status != 'timely':
                print(name, uid, kind, deadline, status, order)
        # 燃料増加まで確認できた機体のみを、警告後も補給できた対照とする。
        for events in by_unit.values():
            starts = [e for e in events if e['kind'] == 'Start']
            if any(warned(e) for e in events):
                groups['control']['warned_units'] += 1
            for i, e in enumerate(starts):
                if 'Err' in e['now'] and any(x['before']['fuel'] > e['before']['fuel'] for x in starts[i+1:]):
                    groups['control']['later_refuel'] += 1
                    if e['now']['Err'] == 'Occupied':
                        groups['control']['occupied_then_refuel'] += 1
                    break
    total = groups['total']
    if sum(total[s] for s in ('timely', 'late', 'miss')) != 257:
        raise ValueError(total)
    print(json.dumps(groups, ensure_ascii=False, indent=2))


if __name__ == '__main__':
    compare(Path(sys.argv[1]), Path(sys.argv[2]))
