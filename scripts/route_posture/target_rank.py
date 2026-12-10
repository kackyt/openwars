# 実際の対局で、中戦車を射程に入れていた P1 の間接攻撃部隊が撃った相手は、
# 見積もりの選び方（与える損害の金額が最大の相手）で何番目だったか。
import json,re,sys,collections,os
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import layered as L
exec(open('.tmp/route_posture/mdtank4_eval.py').read().split('B={}; ATK={}')[0])
B={}; ATK={}; rank=collections.Counter(); kill=collections.Counter(); seen=set()
COST={k:int(v['コスト']) for k,v in L.UNIT.items()}
for s,T,idx,uid,ev,hp,snap in D['sim']:
    if f'{s}_{T}_{uid}' not in D['actual']: continue
    if s not in B:
        B[s]=boards(s); ATK[s]=json.load(open(f'{RUN}/s{s}/seed0.json'))['results'][0]['attacks']
    for k in (6,7):
        r=T+k; b1=B[s].get((r,1))
        if not b1: continue
        mine=[u for u in b1['units'] if u['unit_id']==uid and u['transporting_by'] is None]
        if not mine: continue
        mp=(mine[0]['x'],mine[0]['y'])
        p2=[u for u in b1['units'] if u['player_id']==2 and u['transporting_by'] is None]
        for a in b1['units']:
            t=a['unit_type']
            if a['player_id']!=1 or t not in RANGE or a['transporting_by'] is not None: continue
            lo,hi=RANGE[t]; ap=(a['x'],a['y'])
            if not lo<=L.dist(ap,mp)<=hi or (s,r,a['unit_id']) in seen: continue
            seen.add((s,r,a['unit_id']))
            shots=[x for x in ATK[s] if x['round']==r and x['player']==1 and x['attacker']==a['unit_id']]
            if not shots: continue
            cand=[]
            for u in p2:
                d=L.dist(ap,(u['x'],u['y']))
                if not lo<=d<=hi: continue
                dm=min(u['hp'],L.dmg(t,a['hp'],u['unit_type'],(u['x'],u['y']),d))
                cand.append((COST[u['unit_type']]*dm/100,u['unit_id'],dm>=u['hp']))
            cand.sort(reverse=True)
            tgt=shots[0]['defender']
            pos=[i for i,c in enumerate(cand) if c[1]==tgt]
            rank[pos[0]+1 if pos else '射程外']+=1
            c=[c for c in cand if c[1]==tgt]
            kill['撃った相手を撃破見込み' if c and c[0][2] else '撃破見込みなし']+=1
            kill['撃破見込みの相手が射程内にいた']+=any(x[2] for x in cand)
print('撃った相手の順位（与える損害の金額で並べたとき）:',sorted(rank.items(),key=lambda x:str(x[0])))
print(dict(kill), '件数',sum(rank.values()))
