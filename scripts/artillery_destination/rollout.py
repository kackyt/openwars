"""積んだ後、輸送車と砲台だけを式で動かし、それ以外は人間ログどおりに進めて、どこへ降ろすかを人間と比べる。"""
import os as _os, sys as _sys
HERE = _os.path.dirname(_os.path.abspath(__file__))
OUT = _os.path.join(_os.getcwd(), '.tmp', 'artillery_destination')
_os.makedirs(OUT, exist_ok=True)
if HERE not in _sys.path:
    _sys.path.insert(0, HERE)
import sys,math
from hexlib import dist
from site_features import ev,snaps,board_at,reach,nbrs,movecost,terrain,units,shot_value,wrange,H,W,grid
from multi_turn_site import trips
GUN='砲台'; RMIN,RMAX=wrange(GUN)
NONDIRECT=('砲台','補給輸送車','重自走砲','ロケットランチャー')
HEAVY=('中戦車','重自走砲','重戦車')
ENEMY_HQ=(11,4); OWN_HQ=(21,16)
hq=reach(ENEMY_HQ,'補給輸送車',10**6,set())
own_hq=reach(OWN_HQ,'補給輸送車',10**6,set())
BR=[(x,y) for y in range(H) for x in range(W) if terrain((x,y))=='橋']
PR=[(x,y) for y in range(H) for x in range(W) if terrain((x,y)) in ('都市','工場','首都')]
def zones(c): return [b for b in BR if dist(c,b)<=2]+[p for p in PR if dist(c,p)<=1]
gun_ok=lambda c: movecost[GUN][terrain(c)]<99
_to_hq={}
def to_own_hq(name):
    mt=units[name]['移動タイプ']
    if mt not in _to_hq: _to_hq[mt]=reach(OWN_HQ,name,10**6,set())
    return _to_hq[mt]
def model_target(pos,origin):
    enemies=[u for u in pos.values() if u['pl']==1]
    own=[u for u in pos.values() if u['pl']==2 and not u['loaded']]
    direct=[u for u in own if u['t'] not in NONDIRECT]
    fo=reach(origin,'補給輸送車',10**6,set()); base=hq.get(origin,999)
    cells=[c for c in fo if gun_ok(c)]
    de=lambda c:min((dist(c,e['p']) for e in enemies),default=99)
    dd=lambda c:min((dist(c,o['p']) for o in direct),default=99)
    contact=any(dist(o['p'],e['p'])<=2 for o in direct for e in enemies)
    if contact:
        best=None
        for c in cells:
            if fo[c]+hq.get(c,10**6)-base<=1 and de(c)<=1:
                k=(hq.get(c,0),-fo[c])   # 経路上で最も手前の接触（敵首都から遠い）
                if best is None or k>best[0]: best=(k,c)
        return best and best[1]
    # 接触なし: 要衝の上・敵の進路上（隣も可）・取られない・拠点優先・最も前
    flow=set(); t_en={}
    for e in enemies:
        ce=reach(e['p'],e['t'],10**6,set()); to=to_own_hq(e['t']); tot=ce.get(OWN_HQ)
        mv=int(units[e['t']]['移動力'])
        for c,d in ce.items():
            t_en[c]=min(t_en.get(c,99),math.ceil(d/mv))
            if tot is not None and c in to and d+to[c]<=tot: flow.add(c)
    t_own={}
    for o in direct:
        co=reach(o['p'],o['t'],10**6,{e['p'] for e in enemies}); mv=int(units[o['t']]['移動力'])
        for c,d in co.items(): t_own[c]=min(t_own.get(c,99),math.ceil(d/mv))
    best=None
    for c in cells:
        if not zones(c): continue
        if not (c in flow or any(n in flow for n in nbrs(c))): continue
        if t_own.get(c,99)>t_en.get(c,99): continue
        k=(2 if c in PR else 1, own_hq.get(c,0), -fo[c])
        if best is None or k>best[0]: best=(k,c)
    return best and best[1]
def heavy_key(c,enemies):
    inr=[e for e in enemies if RMIN<=dist(c,e['p'])<=RMAX]
    return (sum(1 for e in inr if e['t'] in HEAVY), sum(sorted((shot_value(e) for e in inr),reverse=True)[:5]))
def rollout(gun,lt,ut,tr,drop,extra=4):
    # 積んだ手番の次の手番の初めの輸送車の位置から始める（積む手番の動きは人間どおり）
    s1=snaps.get((lt+1,2))
    u1={x['entity_index']:x for x in s1['units']}
    truck=(u1[tr]['x'],u1[tr]['y'])
    log=[]
    for t in range(lt+1,ut+extra+1):
        snap=snaps.get((t,2))
        if not snap: break
        pos=board_at(t,ev.index(snap)+1)
        for k in (tr,gun): pos.pop(k,None)   # 人間の輸送車・砲台は除き、模擬の位置を使う
        enemies=[u for u in pos.values() if u['pl']==1]
        occ={u['p'] for u in pos.values() if not u['loaded']}
        target=model_target(pos,truck)
        r=reach(truck,'補給輸送車',5,{e['p'] for e in enemies})
        stops=[c for c in r if c==truck or c not in occ]
        drops={}
        for st in stops:
            for n in nbrs(st):
                if gun_ok(n) and n not in occ and n!=truck: drops.setdefault(n,st)
        if target is None:
            log.append((t,truck,None,'待つ')); continue
        near=[c for c in drops if dist(c,target)<=1]
        if near:
            cell=max(near,key=lambda c:heavy_key(c,enemies)+(-dist(c,target),))
            log.append((t,truck,target,f'降ろす{cell}'))
            return cell,t,log
        togo=reach(target,'補給輸送車',10**6,{e['p'] for e in enemies}-{target})
        truck=min(stops,key=lambda c:(togo.get(c,999),r[c]))
        log.append((t,truck,target,'進む'))
    return None,None,log
res=[]
for gun,lt,ut,tr,drop in trips:
    cell,t,log=rollout(gun,lt,ut,tr,drop)
    d=dist(cell,drop) if cell else None
    res.append(d)
    print(f"gun{gun} 積むT{lt}: 人間 T{ut}に{drop}／式 {'T'+str(t)+'に'+str(cell) if cell else '降ろさず'} 距離{d}  手番差{(t-ut) if t else '-'}")
    for x in log: print('     ',x)
ok=[x for x in res if x is not None]
for k in (0,1,2,3):
    print(f"人間の降ろし先から{k}マス以内に降ろせた: {sum(1 for x in ok if x<=k)}/{len(res)}")
