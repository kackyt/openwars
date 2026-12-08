"""積む手番の盤面で、砲台を置けるマス全部を候補にし、特徴を計算して保存する。"""
import os as _os, sys as _sys
HERE = _os.path.dirname(_os.path.abspath(__file__))
OUT = _os.path.join(_os.getcwd(), '.tmp', 'artillery_destination')
_os.makedirs(OUT, exist_ok=True)
if HERE not in _sys.path:
    _sys.path.insert(0, HERE)
import sys,math,json
from hexlib import dist
from site_features import ev,snaps,board_at,reach,nbrs,movecost,terrain,owner_prop,base_dmg,units,shot_value,wrange,DEF,H as MAPH,W as MAPW
from multi_turn_site import trips
from site_features import features as sf_features
GUN='砲台'; RMIN,RMAX=wrange(GUN); AMMO=5
NONDIRECT=('砲台','補給輸送車','重自走砲','ロケットランチャー')
HEAVY=('中戦車','重自走砲','重戦車')
def prop_owner(t,c):
    for p in snaps[(t,2)]['properties']:
        if (p['x'],p['y'])==c: return p['owner']
    return 0
def cost_val(u): return int(units[u['t']]['コスト'])*u['hp']//100
ALL_TURNS='--all-turns' in sys.argv
AT_DROP='--at-drop' in sys.argv
ENEMY_HQ=(11,4)
OWN_HQ=(21,16)
BRIDGES=[(x,y) for y in range(MAPH) for x in range(MAPW) if terrain((x,y))=='橋']
PROPS=[(x,y) for y in range(MAPH) for x in range(MAPW) if terrain((x,y)) in ('都市','工場','首都')]
# 要衝: 橋と、その周り2マスの都市・平地（砲台を置ける地形）と、拠点
KEYS=set(BRIDGES)|set(PROPS)|{(x,y) for y in range(MAPH) for x in range(MAPW)
    if any(dist((x,y),b)<=2 for b in BRIDGES) and terrain((x,y)) in ('都市','工場','首都','平地')}
# 自軍の首都への移動コスト場（移動の種類ごと。部隊は無視）
_to_own_hq={}
def to_own_hq(name):
    mt=units[name]['移動タイプ']
    if mt not in _to_own_hq: _to_own_hq[mt]=reach(OWN_HQ,name,10**6,set())
    return _to_own_hq[mt]
own_hq_cost=reach(OWN_HQ,'補給輸送車',10**6,set())
# 敵の首都からの移動コスト（戦車の足、部隊は無視）。経路上の判定に使う
hq_cost=reach(ENEMY_HQ,'補給輸送車',10**6,set())
samples=[]
jobs=[]
for gun,lt,ut,tr,drop in trips:
    for t in (range(lt,ut) if ALL_TURNS else [ut] if AT_DROP else [lt]):
        jobs.append((gun,lt,ut,tr,drop,t))
for gun,lt,ut,tr,drop,t in jobs:
    s=snaps[(t,2)]; u0={x['entity_index']:x for x in s['units']}
    who=gun if t==lt else tr
    if AT_DROP:
        u_l={x['entity_index']:x for x in snaps[(lt,2)]['units']}
        if gun not in u_l: continue
        origin=(u_l[gun]['x'],u_l[gun]['y'])
    else:
        if who not in u0: continue
        origin=(u0[who]['x'],u0[who]['y'])
    pos=board_at(t,ev.index(s)+1)
    enemies=[u for u in pos.values() if u['pl']==1]
    own=[u for k,u in pos.items() if u['pl']==2 and not u['loaded'] and k!=gun]
    direct=[u for u in own if u['t'] not in NONDIRECT]
    owndir_west=direct
    r=reach(origin,'補給輸送車',5*40,set())   # 敵を押し出す前提で敵マスも通す
    cands={}
    for c,cost in r.items():
        for n in nbrs(c):
            if movecost[GUN][terrain(n)]>=99: continue
            if any(o['p']==n and o['t']==GUN for o in own): continue
            turns=max(1,math.ceil(cost/5))
            if n not in cands or turns<cands[n]: cands[n]=turns
    if origin in cands: cands[origin]=0
    # 自軍の拠点（都市・工場・首都）と、その2マス以内にいる敵（拠点を脅かす敵）
    own_props=[(p['x'],p['y']) for p in snaps[(t,2)]['properties'] if p['owner']==2]
    lost_props=[(p['x'],p['y']) for p in snaps[(t,2)]['properties'] if p['owner']==1 and owner_prop((p['x'],p['y']))==2]
    raiders=[e for e in enemies if any(dist(e['p'],q)<=2 for q in own_props+lost_props)]
    # 他の砲台（盤上に据わっているもの）がすでに射程に収めている敵
    other_guns=[o for o in own if o['t']==GUN]
    covered={id(e) for e in enemies if any(RMIN<=dist(o['p'],e['p'])<=RMAX for o in other_guns)}
    uncovered=[e for e in enemies if id(e) not in covered]
    # 敵の進路: 敵の今の位置から自軍の首都への最短経路に乗るマス（移動コストの対称性は近似）
    flow_v={}; flow_h={}; flow_n={}; t_en={}
    for e in enemies:
        ce=reach(e['p'],e['t'],10**6,set()); to=to_own_hq(e['t'])
        total=ce.get(OWN_HQ)
        mv=max(1,int(units[e['t']]['移動力']))
        for c,d in ce.items():
            tc=(d+mv-1)//mv
            if tc<t_en.get(c,99): t_en[c]=tc
            if total is not None and c in to and d+to[c]<=total+0:
                v=cost_val(e)
                flow_v[c]=flow_v.get(c,0)+v; flow_n[c]=flow_n.get(c,0)+1
                if e['t'] in HEAVY: flow_h[c]=flow_h.get(c,0)+v
    # 自軍の直接攻撃部隊が各マスへ着く手番（最も早いもの）
    t_own={}; t_push={}
    for o in direct:
        cp=reach(o['p'],o['t'],10**6,set())
        mvp=max(1,int(units[o['t']]['移動力']))
        for c,d in cp.items():
            tc=(d+mvp-1)//mvp
            if tc<t_push.get(c,99): t_push[c]=tc
        co=reach(o['p'],o['t'],10**6,{e['p'] for e in enemies})
        mv=max(1,int(units[o['t']]['移動力']))
        for c,d in co.items():
            tc=(d+mv-1)//mv
            if tc<t_own.get(c,99): t_own[c]=tc
    feats={}
    from_origin=reach(origin,'補給輸送車',10**6,set())
    base=hq_cost.get(origin,10**6)
    for n,turns in cands.items():
        others=[e for e in enemies if e['p']!=n]
        inr=[e for e in others if RMIN<=dist(n,e['p'])<=RMAX]
        vals=sorted((shot_value(e) for e in inr),reverse=True)
        near2=[e for e in others if RMIN<=dist(n,e['p'])<=RMAX+2]
        vals2=sorted((shot_value(e) for e in near2),reverse=True)
        de=min((dist(n,e['p']) for e in enemies),default=99)
        dd=min((dist(n,o['p']) for o in direct),default=99)
        # 周り3マスの戦力（価格×HP）
        own3=sum(cost_val(o) for o in direct if dist(n,o['p'])<=3)
        en3=sum(cost_val(e) for e in enemies if dist(n,e['p'])<=3)
        ter=terrain(n); po=prop_owner(t,n) if ter in ('都市','工場','首都') else -1
        occ_en=any(e['p']==n for e in enemies); occ_own=any(o['p']==n for o in own)
        feats[f"{n[0]},{n[1]}"]=dict(turns=turns,top1=vals[0] if vals else 0,sum=sum(vals),
            topk=sum(vals[:max(0,AMMO-1-turns)]),top5=sum(vals[:AMMO]),n=len(vals),
            heavy=sum(1 for e in inr if e['t'] in HEAVY),sum2=sum(vals2),top5_2=sum(vals2[:AMMO]),
            heavy2=sum(1 for e in near2 if e['t'] in HEAVY),de=de,dd=dd,own3=own3,en3=en3,
            city=int(ter in ('都市','工場','首都')),enemy_city=int(po==1),own_city=int(po==2),
            defv=sum(shot_value(e) for e in raiders if e['p']!=n and RMIN<=dist(n,e['p'])<=RMAX),
            defv5=sum(sorted((shot_value(e) for e in raiders if e['p']!=n and RMIN<=dist(n,e['p'])<=RMAX),reverse=True)[:AMMO]),
            raiders=len(raiders),
            de_unc=min((dist(n,e['p']) for e in uncovered),default=99),
            top5_unc=sum(sorted((shot_value(e) for e in uncovered if e['p']!=n and RMIN<=dist(n,e['p'])<=RMAX),reverse=True)[:AMMO]),
            n_unc=sum(1 for e in uncovered if e['p']!=n and RMIN<=dist(n,e['p'])<=RMAX),
            flow_v=flow_v.get(n,0),flow_h=flow_h.get(n,0),flow_n=flow_n.get(n,0),
            flow1_v=max([flow_v.get(n,0)]+[flow_v.get(m,0) for m in nbrs(n)]),
            mass1=sum(cost_val(e) for e in enemies if dist(n,e['p'])<=1 and e['t'] not in ('軽歩兵','重歩兵')),
            mass2=sum(cost_val(e) for e in enemies if dist(n,e['p'])<=2 and e['t'] not in ('軽歩兵','重歩兵')),
            mass2_all=sum(cost_val(e) for e in enemies if dist(n,e['p'])<=2),
            hv1=sum(cost_val(e) for e in enemies if dist(n,e['p'])<=1 and e['t'] in HEAVY),
            hv2=sum(cost_val(e) for e in enemies if dist(n,e['p'])<=2 and e['t'] in HEAVY),
            props_rng=sum(1 for q in PROPS if RMIN<=dist(n,q)<=RMAX),
            props_rng_en=sum(1 for q in PROPS if RMIN<=dist(n,q)<=RMAX and prop_owner(t,q)==1),
            props_rng_own=sum(1 for q in PROPS if RMIN<=dist(n,q)<=RMAX and prop_owner(t,q)==2),
            fac_rng=sum(1 for q in PROPS if RMIN<=dist(n,q)<=RMAX and terrain(q) in ('工場','首都') and prop_owner(t,q)==1),
            cover_fwd=max([own_hq_cost.get(z,0) for z in KEYS if z==n or RMIN<=dist(n,z)<=RMAX] or [-1]),
            cover_fwd_route=max([own_hq_cost.get(z,0) for z in KEYS if (z==n or RMIN<=dist(n,z)<=RMAX) and (flow_v.get(z,0)>0 or any(flow_v.get(m,0)>0 for m in nbrs(z)))] or [-1]),
            on_key=int(n in KEYS),
            dbridge=min((dist(n,b) for b in BRIDGES),default=99),
            dprop=min((dist(n,q) for q in PROPS),default=99),
            room=sum(1 for m in list(nbrs(n))+[n] if movecost[GUN][terrain(m)]<99 and (m==n or m not in {u['p'] for u in pos.values() if not u['loaded']})),
            t_en=t_en.get(n,99),t_own=t_own.get(n,99),t_push=t_push.get(n,99),fwd=own_hq_cost.get(n,0),
            hq=hq_cost.get(n,999),detour=from_origin.get(n,999)+hq_cost.get(n,999)-base,
            progress=base-hq_cost.get(n,999),
            defense=DEF[ter],occ_en=int(occ_en),occ_own=int(occ_own),road=int(ter in('道路','橋')))
        if f'{n[0]},{n[1]}' in feats and vals:
            ff=sf_features(n,others,own,{u['p'] for u in pos.values() if not u['loaded']}-{n})
            feats[f'{n[0]},{n[1]}'].update(scr=int(ff['scr']),dmg=ff['dmg'])
    samples.append(dict(own_guns=[list(o['p']) for o in own if o['t']==GUN],gun=gun,lt=lt,ut=ut,t=t,drop=list(drop),origin=list(origin),feats=feats,
        n_en=len(enemies)))
json.dump(samples,open(_os.path.join(OUT,'dest_features'+('_all' if ALL_TURNS else '_atdrop' if AT_DROP else '')+'.json'),'w',encoding='utf8'))
for s in samples: print(s['gun'],s['lt'],s['ut'],s['drop'],len(s['feats']), s['feats'].get(f"{s['drop'][0]},{s['drop'][1]}"))
