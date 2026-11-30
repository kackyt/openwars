# 診断用。人間ログを .tmp/human.jsonl、作業ディレクトリを .tmp/rt に置いて、リポジトリ直下から実行する（2026-11-30 の調査で使用）。
import json,sys,collections
sys.path.insert(0,'scripts/map42_analysis/reverse_turn'); sys.path.insert(0,'scripts/map42_analysis')
import line_need as L, breakthrough as b
RNG={"ロケットランチャー": (2, 3), "重自走砲": (3, 5), "砲台": (3, 6), "軽自走砲": (2, 3), "対空ミサイル": (3,5)}
DIRECT={'軽歩兵','重歩兵','装甲車','軽戦車','中戦車','重戦車','対空戦車'}
ev=[json.loads(l) for l in open('.tmp/human.jsonl',encoding='utf-8')]
snap={}
for e in ev:
    if e['event']=='TurnSnapshot': snap.setdefault((e['turn'],e['player']),e)
def conv(s): return [{"unit_id":u['entity_index'],"player_id":u['player'],"x":u['x'],"y":u['y'],"unit_type":b.EN2JA[u['unit_type']],"hp":u['hp']} for u in s['units']]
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
rows=[]
for t in range(8,14):
    start=conv(snap[(t,2)]); end=conv(snap[(t+1,1)])
    owner={(p['x'],p['y']):p['owner'] for p in snap[(t+1,1)]['properties']}
    # 実際のログの命令: UnitMoved（from→to）と直後の結果（攻撃・待機・占領・合流）
    act={}; pending=None
    for e in ev:
        if e['turn']!=t or e['player']!=2: continue
        if e['event']=='UnitMoved': pending=(tuple(e['from']),tuple(e['to']))
        elif pending and e['event'] in ('UnitAttacked','UnitWaited','PropertyCaptureProgressed','PropertyCaptured','UnitMerged'):
            kind={'UnitAttacked':'attack','UnitWaited':'move','UnitMerged':'merge'}.get(e['event'],'capture')
            act[pending[0]]=(pending[1],kind); pending=None
        elif e['event']=='UnitProduced': continue
    ev_t=[e for e in ev if e['turn']==t and e['player']==2]
    merged={(e.get('x'),e.get('y')) for e in ev_t if e['event']=='UnitMerged'}
    endocc={(u['x'],u['y']):u for u in end}
    cells,_,_=L.per_cell(end)
    needed={c for c,k,n in cells if n and k=='own'}
    th=threat_map(end,endocc)
    for u in start:
        if u['player_id']!=2 or u['unit_type'] not in DIRECT: continue
        p=(u['x'],u['y'])
        to,kind=act.get(p,(p,'none'))
        # 終わりの盤面で、この部隊を開始位置に戻したときの到達
        occ=dict(endocc)
        if to in occ and occ[to]['player_id']==2: occ.pop(to)
        me=dict(u)
        reach=b.reachable(me,occ)
        fwd=[q for q in reach if q[1]>=8 and q not in occ]
        def feats(q):
            nb=list(b.neighbors(*q))
            return dict(prop=(q in owner and owner[q]!=2) or any(n in owner and owner[n]!=2 for n in nb),
                        allies=sum(1 for n in nb if n in endocc and endocc[n]['player_id']==2 and n!=to),
                        threat=th[q], foes=sum(1 for n in nb if n in endocc and endocc[n]['player_id']==1))
        best=max((feats(q)['allies'] for q in fwd), default=None)
        rows.append(dict(t=t,unit=u['unit_type'],hp=u['hp'],start=p,end=to,kind=kind,
                         advanced=to[1]>=8, could=bool(fwd), end_needed=to in needed,
                         start_on_forest=p in set(L.FOREST), end_on_forest=to in set(L.FOREST),
                         fwd_feats=[(q,feats(q)) for q in fwd]))
json.dump(rows,open('.tmp/advance_rows.json','w'),default=list)
c=collections.Counter()
for x in rows:
    if not x['could']: c[(x['t'],'前へ出られない')]+=1; continue
    if x['advanced']: c[(x['t'],'前へ出た'+('(攻撃)' if x['kind']=='attack' else ''))]+=1
    elif x['end_needed']: c[(x['t'],'出られたが守る森に残る'+('(攻撃)' if x['kind']=='attack' else ''))]+=1
    elif x['kind']=='attack': c[(x['t'],'出られたが後ろで攻撃')]+=1
    else: c[(x['t'],'出られたが後ろで待機/その他')]+=1
for t in range(8,14):
    print(f"T{t}", {k[1]:v for k,v in c.items() if k[0]==t})
