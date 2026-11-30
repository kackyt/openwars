"""攻撃しない元気な直接攻撃の部隊（HP50以上）が前（y>=8）へ出られたとき、「倒されない前のマス」があったか、
実際に前へ出たかを、人間（実際のログ）と V4 の版で比べる（診断用）。

「倒されない」: 手番の終わりの盤面にその部隊を置き、次の敵手番の攻撃を、各敵1回・倒せる自軍から割り当てる
予測（line_vulnerability.py の predict、射点の取り合いあり）で、その部隊が倒す対象に入らないこと。
人間ログを .tmp/human.jsonl、作業ディレクトリを .tmp/rt に置いて、リポジトリ直下から実行する。
使い方: python -X utf8 study_safe_advance.py ivkBRe ivkBReN
"""
import json, sys, collections, os
HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, "..")); sys.path.insert(0, HERE)
import breakthrough as b, line_need as L
_src = open(os.path.join(HERE, "..", "line_vulnerability.py"), encoding="utf-8").read()
exec(_src[:_src.index("def forest_ids")])
DIRECT = {'軽歩兵', '重歩兵', '装甲車', '軽戦車', '中戦車', '重戦車', '対空戦車'}


def dies(u, q, board):
    me = dict(u); me['x'], me['y'] = q; me['unit_id'] = 'ME'
    return 'ME' in predict(board + [me], unique_attack_tiles=True)


def cases(start, end, moves):
    out = []
    endocc = {(u['x'], u['y']): u for u in end}
    for u in start:
        if u['player_id'] != 2 or u['unit_type'] not in DIRECT or u['hp'] < 50:
            continue
        p = (u['x'], u['y']); to, kind = moves.get(p, (p, 'none'))
        if kind in ('attack', 'capture', 'merge') or p[1] >= 8:
            continue
        board = [w for w in end if (w['x'], w['y']) != to]
        occ = {(w['x'], w['y']): w for w in board}
        fwd = [q for q in b.reachable(dict(u), occ) if q[1] >= 8 and q not in occ]
        if not fwd:
            continue
        safe = [q for q in fwd if not dies(u, q, board)]
        out.append(dict(pos=p, to=to, hp=u['hp'], advanced=to[1] >= 8, safe=bool(safe),
                        to_dies=dies(u, to, board)))
    return out


def human():
    ev = [json.loads(l) for l in open('.tmp/human.jsonl', encoding='utf-8')]
    snap = {}
    for e in ev:
        if e['event'] == 'TurnSnapshot':
            snap.setdefault((e['turn'], e['player']), e)
    conv = lambda s: [{"unit_id": u['entity_index'], "player_id": u['player'], "x": u['x'], "y": u['y'],
                       "unit_type": b.EN2JA[u['unit_type']], "hp": u['hp']} for u in s['units']]
    res = []
    for t in range(8, 14):
        moves = {}; pending = None
        for e in ev:
            if e['turn'] != t or e['player'] != 2:
                continue
            if e['event'] == 'UnitMoved':
                pending = e
            elif pending and e['event'] in ('UnitAttacked', 'UnitWaited', 'PropertyCaptureProgressed', 'PropertyCaptured', 'UnitMerged'):
                kind = {'UnitAttacked': 'attack', 'UnitWaited': 'wait', 'UnitMerged': 'merge'}.get(e['event'], 'capture')
                moves[tuple(pending['from'])] = (tuple(pending['to']), kind); pending = None
        for c in cases(conv(snap[(t, 2)]), conv(snap[(t + 1, 1)]), moves):
            c['t'] = t; res.append(c)
    return res


def v4(v):
    sh = {h['turn']: h for h in json.load(open('.tmp/rt/p2start.json'))['results'][0]['strategic_history']}
    res = []
    for t in range(8, 14):
        start = [{"unit_id": i, "player_id": u['player_id'], "x": u['x'], "y": u['y'], "unit_type": u['unit_type'], "hp": u['hp']}
                 for i, u in enumerate(sh[t]['units'])]
        for s in range(1, 13):
            r = json.load(open(f'.tmp/rt/runs/{v}/t{t}-s{s}.json'))
            moves = {}
            for a in r['actions']:
                if not a['actor']:
                    continue
                c = a['command']
                kind = 'attack' if c.startswith('Attack') else 'capture' if c.startswith('Capture') else 'merge' if c.startswith('Merge') else 'wait'
                moves[tuple(a['actor'][0]['from'])] = (tuple(a['actor'][0]['to']), kind)
            for c in cases(start, L.probe_board(r), moves):
                c['t'] = t; c['seed'] = s; res.append(c)
    return res


def summary(name, rows, n):
    cnt = collections.Counter(('倒されない前のマスあり' if r['safe'] else '倒されない前のマスなし', '前へ出た' if r['advanced'] else '残った') for r in rows)
    print(name, {k: round(v / n, 2) for k, v in sorted(cnt.items())})
    dead = sum(r['to_dies'] for r in rows if r['advanced'])
    print('   前へ出た先で倒される予測', round(dead / n, 2))


if __name__ == "__main__":
    h = human()
    summary('人間（1局）', h, 1)
    for r in h:
        print('   ', f"T{r['t']} HP{r['hp']} {r['pos']}->{r['to']} 倒されない前のマス{'あり' if r['safe'] else 'なし'} {'前へ出た' if r['advanced'] else '残った'}")
    for v in sys.argv[1:]:
        summary(f'{v}（12局平均）', v4(v), 12)
