"""1段目: 前線の計画を人間ログで実現した位置で与え、見越した運搬ロジックで手番を進めて、人間と同じ所へ降ろせるか。"""
import os as _os, sys as _sys
HERE = _os.path.dirname(_os.path.abspath(__file__))
OUT = _os.path.join(_os.getcwd(), '.tmp', 'artillery_destination')
_os.makedirs(OUT, exist_ok=True)
if HERE not in _sys.path:
    _sys.path.insert(0, HERE)
import sys,math
exec(open(_os.path.join(HERE,'rollout.py'),encoding='utf8').read().split("def rollout(")[0])
_end={}
EXCLUDE=set()
ROUTE_DETOUR=None
FRONT_ONLY=True
def end_of_turn(tau):
    '''人間の手番 tau を終えた盤面（相手の次の手番の初めのスナップショット）。自軍の直接部隊の位置と、全部隊の占有。
    対象の砲台・輸送車（EXCLUDE）は除く。'''
    key=(tau,frozenset(EXCLUDE))
    if key in _end: return _end[key]
    s=snaps.get((tau+1,1))
    if not s: _end[key]=None; return None
    units_=[u for u in s['units'] if u['entity_index'] not in EXCLUDE]
    from site_features import EN
    direct=[(u['x'],u['y']) for u in units_ if u['player']==2 and EN[u['unit_type']] not in NONDIRECT]
    enemy=[(u['x'],u['y']) for u in units_ if u['player']==1]
    if FRONT_ONLY:
        # 前線の部隊: 手番の終わりに敵から2マス以内に居る自軍の直接攻撃部隊
        direct=[d for d in direct if any(dist(d,e)<=2 for e in enemy)]
    occ={(u['x'],u['y']) for u in units_}
    _end[key]=(direct,occ); return _end[key]
USE_END=True
_front={}
def own_direct_at(tau):
    if USE_END:
        e=end_of_turn(tau)
        return e[0] if e else None
    if tau in _front: return _front[tau]
    s=snaps.get((tau,2))
    if not s: _front[tau]=None; return None
    pos=board_at(tau,ev.index(s)+1)
    r=[u['p'] for u in pos.values() if u['pl']==2 and not u['loaded'] and u['t'] not in NONDIRECT]
    _front[tau]=r; return r
LAST=max(t for t,p in snaps if p==2)
def free_at_end(D,tau):
    e=end_of_turn(tau)
    if not e: return True
    return D not in e[1]
def vacated(D,tau):
    '''手番の初めに自軍の直接部隊が居て、手番の終わりに空いたマス（前衛を前へ出した足元）。'''
    st=_start_direct(tau)
    return D in st and free_at_end(D,tau)
_sd={}
def _start_direct(tau):
    if tau in _sd: return _sd[tau]
    s=snaps.get((tau,2))
    if not s: _sd[tau]=set(); return _sd[tau]
    pos=board_at(tau,ev.index(s)+1)
    _sd[tau]={u['p'] for u in pos.values() if u['pl']==2 and not u['loaded'] and u['t'] not in NONDIRECT}
    return _sd[tau]
def behind_planned_front(D,tau):
    F=own_direct_at(min(tau,LAST)) or []
    near=[u for u in F if dist(D,u)<=1]
    if not near: return False
    # 計画上の前衛より前に出ない（敵首都までのコストが、近くの前衛のうち最も前の部隊以上）
    near2=[u for u in F if dist(D,u)<=2]
    return hq.get(D,999)>=min(hq.get(u,999) for u in near2)
def choose(score,enemies,truck,t,stops,r,occ_enemy,own_now,occ_block=frozenset()):
    # 輸送車が各マスの隣へ着くコスト（敵のマスは通れない）
    far=reach(truck,'補給輸送車',5*12,occ_enemy)
    adj_cost={}
    for c,d in far.items():
        for n in nbrs(c):
            if gun_ok(n) and n not in occ_enemy and n not in occ_block:
                adj_cost[n]=min(adj_cost.get(n,10**6),d)
    # 方面: 輸送車の今の位置から敵首都への経路の帯（迂回 ROUTE_DETOUR 以内）
    fo=reach(truck,'補給輸送車',10**6,set()); base=hq.get(truck,999)
    best=None
    for D,c in adj_cost.items():
        if ROUTE_DETOUR is not None and fo.get(D,10**6)+hq.get(D,10**6)-base>ROUTE_DETOUR: continue
        k=0 if c<=5 else math.ceil((c-5)/5)
        tau=t+k
        if not behind_planned_front(D,tau) or not free_at_end(D,tau): continue
        key=score(D,enemies,tau)+(-k,)
        if best is None or key>best[0]: best=(key,D,k)
    return best
def on_front(D,tau):
    F=own_direct_at(min(tau,LAST)) or []
    return D in F
SCORES={
 '前衛を出した足元＞最も前':lambda D,en,tau:(vacated(D,tau),-hq.get(D,999))+heavy_key(D,en),
 '最も前（手番の終わりの前線の後ろ）':lambda D,en,tau:(-hq.get(D,999),)+heavy_key(D,en),
 '前衛を出した足元＞重戦力の数':lambda D,en,tau:(vacated(D,tau),)+heavy_key(D,en)+(-hq.get(D,999),),
 '前衛の足元＞最も前':lambda D,en,tau:(on_front(D,tau),-hq.get(D,999))+heavy_key(D,en),
 '前衛の足元＞重戦力の数':lambda D,en,tau:(on_front(D,tau),)+heavy_key(D,en)+(-hq.get(D,999),),
 '前衛の足元＞最も前（重戦力が射程にあるもの）':lambda D,en,tau:(on_front(D,tau) and heavy_key(D,en)[0]>0,-hq.get(D,999))+heavy_key(D,en),
 '最も前':lambda D,en,tau:(-hq.get(D,999),)+heavy_key(D,en),
 '重戦力の数':lambda D,en,tau:heavy_key(D,en)+(-hq.get(D,999),),
}
def rollout_oracle(gun,lt,ut,tr,drop,score,extra=6):
    EXCLUDE.clear(); EXCLUDE.update({gun,tr})
    s1=snaps.get((lt+1,2)); u1={x['entity_index']:x for x in s1['units']}
    truck=(u1[tr]['x'],u1[tr]['y']); log=[]
    for t in range(lt+1,ut+extra+1):
        snap=snaps.get((t,2))
        if not snap: break
        pos=board_at(t,ev.index(snap)+1)
        for k in (tr,gun): pos.pop(k,None)
        enemies=[u for u in pos.values() if u['pl']==1]
        own_now={u['p'] for u in pos.values() if u['pl']==2 and not u['loaded']}
        occ={u['p'] for u in pos.values() if not u['loaded'] and not (u['pl']==2 and u['t'] not in NONDIRECT)}
        occ_all={u['p'] for u in pos.values() if not u['loaded']}
        occ_enemy={e['p'] for e in enemies}
        direct=[u for u in pos.values() if u['pl']==2 and not u['loaded'] and u['t'] not in NONDIRECT]
        contact=any(dist(o['p'],e['p'])<=2 for o in direct for e in enemies)
        r=reach(truck,'補給輸送車',5,occ_enemy)
        stops=[c for c in r if c==truck or c not in occ_all]
        drops={}
        for st in stops:
            for n in nbrs(st):
                if gun_ok(n) and n not in occ and n!=truck: drops.setdefault(n,st)
        if not contact:
            target=model_target(pos,truck)
            if target is None: log.append((t,truck,None,'待つ')); continue
            near=[c for c in drops if dist(c,target)<=1]
            if near:
                cell=max(near,key=lambda c:((c==target),(c in PR))+heavy_key(c,enemies)); log.append((t,truck,target,f'降ろす{cell}')); return cell,t,log
            togo=reach(target,'補給輸送車',10**6,occ_enemy-{target})
            truck=min(stops,key=lambda c:(togo.get(c,999),r[c])); log.append((t,truck,target,'進む(迎撃)')); continue
        best=choose(score,enemies,truck,t,stops,r,occ_enemy,own_now,occ-occ_enemy)
        if best is None: log.append((t,truck,None,'待つ')); continue
        _,D,k=best
        if k==0:
            near=[c for c in drops if dist(c,D)<=1 and behind_planned_front(c,t) and free_at_end(c,t)]
            if near:
                cell=max(near,key=lambda c:heavy_key(c,enemies)+((c in PR),-dist(c,D))); log.append((t,truck,D,f'降ろす{cell}')); return cell,t,log
        togo=reach(D,'補給輸送車',10**6,occ_enemy-{D})
        truck=min(stops,key=lambda c:(togo.get(c,999),r[c])); log.append((t,truck,D,f'進む(着くのは{k}手番後)'))
    return None,None,log
import itertools
for ROUTE_DETOUR,(name,sc) in itertools.product((None,2),list(SCORES.items())[:3]):
    res=[]
    print('=====',name,'方面=経路の帯 迂回≤',ROUTE_DETOUR)
    for gun,lt,ut,tr,drop in trips:
        cell,t,log=rollout_oracle(gun,lt,ut,tr,drop,sc)
        d=dist(cell,drop) if cell else None; res.append((d,(t-ut) if t else None))
        print(f"gun{gun} 積むT{lt}: 人間 T{ut}{drop}／式 {'T'+str(t)+str(cell) if cell else '降ろさず'} 距離{d} 手番差{(t-ut) if t else '-'}  経過:{' '.join(f'T{x[0]}{x[3]}' for x in log)}")
    for k in (0,1,2):
        print(f"  {k}マス以内 {sum(1 for d,_ in res if d is not None and d<=k)}/15   うち手番差±1以内 {sum(1 for d,dt in res if d is not None and d<=k and dt is not None and abs(dt)<=1)}/15")
