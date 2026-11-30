# 診断用。人間ログを .tmp/human.jsonl、作業ディレクトリを .tmp/rt に置いて、リポジトリ直下から実行する（2026-11-30 の調査で使用）。
"""人間の直接攻撃ごとに、攻撃の直前の盤面で、同じ標的を攻撃できたマスと、選んだマスの地形防御を比べる。"""
import json,sys,collections
sys.path.insert(0,'scripts/map42_analysis/reverse_turn'); sys.path.insert(0,'scripts/map42_analysis')
import line_need as L, breakthrough as b
DIRECT={'軽歩兵','重歩兵','装甲車','軽戦車','中戦車','重戦車','対空戦車'}
ev=[json.loads(l) for l in open('.tmp/human.jsonl',encoding='utf-8')]
snap={}
for e in ev:
    if e['event']=='TurnSnapshot': snap.setdefault((e['turn'],e['player']),e)
res=collections.Counter(); ex=[]
for t in range(5,14):
    units={u['entity_index']:{"unit_id":u['entity_index'],"player_id":u['player'],"x":u['x'],"y":u['y'],"unit_type":b.EN2JA[u['unit_type']],"hp":u['hp']} for u in snap[(t,2)]['units']}
    pending=None
    for e in [x for x in ev if x['turn']==t and x['player']==2]:
        k=e['event']
        if k=='UnitProduced': continue
        if k=='UnitMoved':
            pending=e; continue
        if k=='UnitAttacked' and pending and pending['entity'] in units and e['defender'] in units:
            u=units[pending['entity']]; f=units[e['defender']]
            fr,to=tuple(pending['from']),tuple(pending['to']); dpos=(f['x'],f['y'])
            if u['unit_type'] in DIRECT and b.dist(to,dpos)==1:
                occ={(v['x'],v['y']):v for k2,v in units.items() if k2!=u['unit_id']}
                me=dict(u); me['x'],me['y']=fr
                reach=b.reachable(me,occ)|{fr}
                tiles=[q for q in b.neighbors(*dpos) if q in reach and q not in occ]
                if to not in tiles: res['（判定外）']+=1
                else:
                    best=max(b.defense[b.terrain[q]] for q in tiles)
                    mine=b.defense[b.terrain[to]]
                    if mine==best: res['最も防御の高いマス']+=1
                    else:
                        res['防御の低いマス']+=1
                        ex.append((t,u['unit_type'][:3],fr,'→',to,b.terrain[to],'標的',dpos,f['unit_type'][:3],f['hp'],'候補',[(q,b.terrain[q]) for q in tiles]))
            pending=None
        # 盤面の更新
        if k=='UnitMoved': pass
        if pending is None and k in ('UnitAttacked',):
            pass
        if k in ('UnitAttacked','UnitWaited','PropertyCaptureProgressed','UnitMerged'):
            pass
    # 2巡目で盤面更新を正しく入れる
res=collections.Counter(); ex=[]
for t in range(5,14):
    units={u['entity_index']:{"unit_id":u['entity_index'],"player_id":u['player'],"x":u['x'],"y":u['y'],"unit_type":b.EN2JA[u['unit_type']],"hp":u['hp']} for u in snap[(t,2)]['units']}
    pending=None
    for e in [x for x in ev if x['turn']==t and x['player']==2]:
        k=e['event']
        if k=='UnitProduced': continue
        if k=='UnitMoved':
            pending=e
            continue
        if k=='UnitAttacked' and pending and pending['entity'] in units and e['defender'] in units:
            u=units[pending['entity']]; f=units[e['defender']]
            fr,to=tuple(pending['from']),tuple(pending['to']); dpos=(f['x'],f['y'])
            if u['unit_type'] in DIRECT and b.dist(to,dpos)==1:
                occ={(v['x'],v['y']):v for k2,v in units.items() if k2!=u['unit_id']}
                me=dict(u); me['x'],me['y']=fr
                reach=b.reachable(me,occ)|{fr}
                tiles=[q for q in b.neighbors(*dpos) if q in reach and q not in occ]
                if to not in tiles: res['（判定外）']+=1
                else:
                    best=max(b.defense[b.terrain[q]] for q in tiles)
                    mine=b.defense[b.terrain[to]]
                    if mine==best: res['最も防御の高いマス']+=1
                    else:
                        res['防御の低いマス']+=1
                        ex.append((t,u['unit_type'][:3],fr,'→',to,b.terrain[to],'標的',dpos,f['unit_type'][:3],f['hp'],'候補',[(q,b.terrain[q]) for q in tiles]))
        if pending is not None and k in ('UnitAttacked','UnitWaited','PropertyCaptureProgressed','PropertyCaptured','UnitMerged'):
            ent=pending['entity']
            if ent in units:
                units[ent]['x'],units[ent]['y']=pending['to']
            pending=None
        if k=='UnitAttacked':
            if e['defender'] in units and e['defender_hp_after']==0: units.pop(e['defender'])
            if e['attacker'] in units and e.get('attacker_hp_after')==0: units.pop(e['attacker'])
        if k=='UnitDestroyed' and e['entity'] in units: units.pop(e['entity'])
        if k=='UnitMerged' and e['source'] in units: units.pop(e['source'])
print(dict(res))
for x in ex: print(x)
