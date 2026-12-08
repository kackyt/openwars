import os as _os, sys as _sys
HERE = _os.path.dirname(_os.path.abspath(__file__))
OUT = _os.path.join(_os.getcwd(), '.tmp', 'artillery_destination')
_os.makedirs(OUT, exist_ok=True)
if HERE not in _sys.path:
    _sys.path.insert(0, HERE)
import sys,json
from hexlib import dist
from site_features import ev,snaps,board_at,reach,nbrs,units,wrange,base_dmg
from multi_turn_site import trips
exec(open(_os.path.join(HERE,'dest_phase.py'),encoding='utf8').read().split("FORMS={'A のみ'")[0])
TR={(g,lt):tr for g,lt,ut,tr,drop in trips}
S=json.load(open(_os.path.join(OUT,'dest_features_all.json'),encoding='utf8'))
def contact(s): return any(f['de']<=1 and f['dd']<=1 for f in s['feats'].values())
model=lambda s: switch(A,none)(s) if contact(s) else switch(Z2,none)(s)
def threatened_cells(pos):
    """次の敵手番に、敵が隣へ来て直接攻撃できるマス、または間接射程に入るマス。"""
    own={x['p'] for x in pos.values() if x['pl']==2 and not x['loaded']}
    occ={x['p'] for x in pos.values() if not x['loaded']}
    th=set()
    for e in [x for x in pos.values() if x['pl']==1]:
        lo,hi=wrange(e['t'])
        if lo>=2:
            for d in [(a,b) for a in range(30) for b in range(22)]:
                if lo<=dist(d,e['p'])<=hi: th.add(d)
        else:
            r=reach(e['p'],e['t'],int(units[e['t']]['移動力']),own)
            for c in r:
                if c==e['p'] or c not in occ:
                    th.add(c); th.update(nbrs(c))
    return th
rows=[]
for s in S:
    t=s['t']; tr=TR[(s['gun'],s['lt'])]
    snap=snaps[(t,2)]; u={x['entity_index']:x for x in snap['units']}
    nxt=snaps.get((t+1,2))
    if tr not in u or not nxt: continue
    un={x['entity_index']:x for x in nxt['units']}
    if tr not in un: continue
    cur=(u[tr]['x'],u[tr]['y']); actual=(un[tr]['x'],un[tr]['y'])
    items=model(s)
    if not items: continue
    target=max(items)[1]
    pos=board_at(t,ev.index(snap)+1)
    enemies={x['p'] for x in pos.values() if x['pl']==1}
    occ={x['p'] for x in pos.values() if not x['loaded']}
    th=threatened_cells(pos)
    if t==s['lt']: continue   # 積む手番は砲台を迎えに行く動きなので除く
    r=reach(cur,'補給輸送車',5,enemies)
    stops=[c for c in r if c==cur or c not in occ]
    # 目標の隣まで、輸送車の移動コストでどれだけ残るか（敵のマスは通れない）
    togo=reach(target,'補給輸送車',10**6,enemies-{target})
    left=lambda c:min([togo.get(n,999) for n in nbrs(target) if n in togo and n==c]+[togo.get(c,999)])
    pred_plain=min(stops,key=lambda c:(left(c),r[c]))
    safe=[c for c in stops if c not in th]
    pred_safe=min(safe,key=lambda c:(left(c),r[c])) if safe else cur
    rows.append((s['gun'],t,cur,actual,pred_plain,pred_safe,actual in th))
n=len(rows)
print(f"人間の輸送車の次の位置が敵の攻撃の届くマスだった: {sum(1 for r in rows if r[6])}/{n}")
for k in (0,1,2):
    print(f"{k}マス以内  安全条件なし: {sum(1 for r in rows if dist(r[4],r[3])<=k)}/{n}   安全条件あり: {sum(1 for r in rows if dist(r[5],r[3])<=k)}/{n}")
for r in rows:
    if dist(r[5],r[3])>2: print('  外れ',f"gun{r[0]} T{r[1]} 輸送車{r[2]} 人間{r[3]} 予測(安全){r[5]} 人間の次は危険マス:{r[6]}")
