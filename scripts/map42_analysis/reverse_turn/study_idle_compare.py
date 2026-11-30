# 診断用。人間ログを .tmp/human.jsonl、作業ディレクトリを .tmp/rt に置いて、リポジトリ直下から実行する（2026-11-30 の調査で使用）。
"""攻撃しなかった直接攻撃の部隊（HP50以上）について、前（y>=8）へ出られたか、出たか、前のマスを攻撃しうる敵の数を、
人間（実際のログ）と V4 の版で比べる。盤面は手番の終わり（その部隊だけ開始位置に戻して到達を求める）。"""
import json,sys,collections
sys.path.insert(0,'scripts/map42_analysis/reverse_turn'); sys.path.insert(0,'scripts/map42_analysis')
import line_need as L, breakthrough as b
RNG={"ロケットランチャー": (2, 3), "重自走砲": (3, 5), "砲台": (3, 6), "軽自走砲": (2, 3)}
DIRECT={'軽歩兵','重歩兵','装甲車','軽戦車','中戦車','重戦車','対空戦車'}
g=json.load(open('.tmp/rt/p2start.json'))['results'][0]
sh={h['turn']:h for h in g['strategic_history']}
def threat_map(units,occ):
    th=collections.Counter()
    for f in units:
        if f['player_id']!=1 or b.units_md[f['unit_type']]['移動タイプ']=='航空': continue
        if f['unit_type'] in RNG:
            lo,hi=RNG[f['unit_type']]
            for p in b.terrain:
                if lo<=b.dist((f['x'],f['y']),p)<=hi: th[p]+=1
        else:
            for p in b.reachable(f,occ):
                for n in list(b.neighbors(*p)): th[n]+=1
    return th
DETAIL=[]; T_NOW=[0]
def bucket(x): return '0-9' if x<10 else ('10-19' if x<20 else '20+')
def analyze(start, end, moves):
    """moves: {開始位置: (終わりの位置, 種類)}"""
    endocc={(u['x'],u['y']):u for u in end}
    th=threat_map(end,endocc)
    out=collections.Counter()
    for u in start:
        if u['player_id']!=2 or u['unit_type'] not in DIRECT or u['hp']<50: continue
        p=(u['x'],u['y']); to,kind=moves.get(p,(p,'none'))
        if kind in ('attack','capture','merge'): continue
        occ=dict(endocc)
        if to in occ and occ[to]['player_id']==2: occ.pop(to)
        fwd=[q for q in b.reachable(dict(u),occ) if q[1]>=8 and q not in occ]
        if not fwd or p[1]>=8: continue
        best=min(th[q] for q in fwd)
        out[(bucket(best),'前へ出た' if to[1]>=8 else '残った')]+=1
        if DETAIL is not None and bucket(best)=='0-9' and to[1]<8: DETAIL.append((T_NOW[0],u['unit_type'][:3],u['hp'],p,to,kind,b.terrain[to]))
    return out
def human():
    ev=[json.loads(l) for l in open('.tmp/human.jsonl',encoding='utf-8')]
    snap={}
    for e in ev:
        if e['event']=='TurnSnapshot': snap.setdefault((e['turn'],e['player']),e)
    conv=lambda s:[{"unit_id":u['entity_index'],"player_id":u['player'],"x":u['x'],"y":u['y'],"unit_type":b.EN2JA[u['unit_type']],"hp":u['hp']} for u in s['units']]
    tot=collections.Counter()
    for t in range(8,14):
        moves={}; pending=None
        for e in ev:
            if e['turn']!=t or e['player']!=2: continue
            if e['event']=='UnitProduced': continue
            if e['event']=='UnitMoved': pending=e
            elif pending and e['event'] in ('UnitAttacked','UnitWaited','PropertyCaptureProgressed','PropertyCaptured','UnitMerged'):
                kind={'UnitAttacked':'attack','UnitWaited':'wait','UnitMerged':'merge'}.get(e['event'],'capture')
                moves[tuple(pending['from'])]=(tuple(pending['to']),kind); pending=None
        tot+=analyze(conv(snap[(t,2)]),conv(snap[(t+1,1)]),moves)
    return tot
def v4(v):
    tot=collections.Counter()
    for t in range(8,14):
        start=[{"unit_id":i,"player_id":u['player_id'],"x":u['x'],"y":u['y'],"unit_type":u['unit_type'],"hp":u['hp']} for i,u in enumerate(sh[t]['units'])]
        T_NOW[0]=t
        for s in range(1,13):
            r=json.load(open(f'.tmp/rt/runs/{v}/t{t}-s{s}.json'))
            end=L.probe_board(r)
            moves={}
            for a in r['actions']:
                if not a['actor']: continue
                c=a['command']
                kind='attack' if c.startswith('Attack') else 'capture' if c.startswith('Capture') else 'merge' if c.startswith('Merge') else 'wait'
                moves[tuple(a['actor'][0]['from'])]=(tuple(a['actor'][0]['to']),kind)
            tot+=analyze(start,end,moves)
    return {k:round(n/12,2) for k,n in tot.items()}
print('人間（1局）',sorted(human().items()))
for v in sys.argv[1:]: print(v,'（12局平均）',sorted(v4(v).items()))
