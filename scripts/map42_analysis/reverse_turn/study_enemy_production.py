"""手番の終わりの盤面で、敵の生産拠点のうち次の敵手番に生産に使える数を数える（診断用）。

使えない: 自軍の部隊が上にいる、または敵の部隊が上にいて、その部隊が動ける空きマスがない
（自軍の ZOC と占有で出られない）。生産拠点は V200（v100/production.rs）と同じく、敵の所有で、
敵の首都から距離 PRODUCTION_RANGE 以内の首都・都市・工場・空港・港。
人間ログを .tmp/human.jsonl、作業ディレクトリを .tmp/rt に置いて、リポジトリ直下から実行する。
使い方: python -X utf8 study_enemy_production.py ivkBReS [対照の名前 ...]
"""
import json, sys, os, collections, statistics as st
HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, "..")); sys.path.insert(0, HERE)
import breakthrough as b, line_need as L
PROD = {'首都', '都市', '工場', '空港', '港'}
sh = {h['turn']: h for h in json.load(open('.tmp/rt/p2start.json'))['results'][0]['strategic_history']}


def usable(units, t):
    ep = [(p['x'], p['y']) for p in sh[t]['properties'] if p['owner'] == 1 and b.terrain[(p['x'], p['y'])] in PROD
          and b.dist((p['x'], p['y']), b.CAPITAL_P1) <= b.PRODUCTION_RANGE]
    occ = {(u['x'], u['y']): u for u in units}
    free = 0; pinned = 0; ours = 0
    for p in ep:
        o = occ.get(p)
        if o is None:
            free += 1
        elif o['player_id'] == 2:
            ours += 1
        else:
            moves = [q for q in b.reachable(o, occ) if q != p and q not in occ]
            if moves:
                free += 1
            else:
                pinned += 1
    return free, ours, pinned


def from_human():
    ev = [json.loads(l) for l in open('.tmp/human.jsonl', encoding='utf-8')]
    snap = {}
    for e in ev:
        if e['event'] == 'TurnSnapshot':
            snap.setdefault((e['turn'], e['player']), e)
    out = {}
    for t in range(8, 14):
        units = [{"unit_id": u['entity_index'], "player_id": u['player'], "x": u['x'], "y": u['y'],
                  "unit_type": b.EN2JA[u['unit_type']], "hp": u['hp']} for u in snap[(t + 1, 1)]['units']]
        out[t] = usable(units, t)
    return out


def from_runs(path):
    out = {}
    for t in range(8, 14):
        rows = []
        for s in range(1, 13):
            try:
                r = json.load(open(f'.tmp/rt/{path}/t{t}-s{s}.json'))
            except FileNotFoundError:
                break
            rows.append(usable(L.probe_board(r), t))
        if rows:
            out[t] = tuple(round(st.mean(x[i] for x in rows), 2) for i in range(3))
    return out


if __name__ == "__main__":
    cols = [('人間ログ', from_human()), ('人間の再生', from_runs('human-replay'))] + [(v, from_runs(f'runs/{v}')) for v in sys.argv[1:]]
    print('手番 | ' + ' | '.join(f'{n}（使える / 自軍が上 / 敵が出られない）' for n, _ in cols))
    for t in range(13, 7, -1):
        print(f'T{t} | ' + ' | '.join(str(c.get(t, '-')) for _, c in cols))
