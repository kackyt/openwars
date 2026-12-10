# 実際の対局で、P1 の手番の初めに中戦車を射程に入れていた P1 の間接攻撃部隊が、その手番に何をしたか。
import json,re,sys,collections,os
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import layered as L
D=json.load(open('.tmp/route_posture/mdtank2.json'))
RUN='.tmp/art20/kc1b_dbg'
RANGE={'重自走砲':(3,5),'砲台':(3,6)}
def ja(t): return L.EN_TO_JA.get(t,t)
def boards(s):
    b={}
    for l in open(f'{RUN}/s{s}/seed0.log'):
        m=re.match(r'BOARD T(\d+) P(\d) (.*)',l)
        if m: b[(int(m.group(1)),int(m.group(2)))]=json.loads(m.group(3))
    return b
B={}; ATK={}
res=collections.Counter(); other=collections.Counter(); seen=set()
for s,T,idx,uid,ev,hp,snap in D['sim']:
    if f'{s}_{T}_{uid}' not in D['actual']: continue
    if s not in B:
        B[s]=boards(s); ATK[s]=json.load(open(f'{RUN}/s{s}/seed0.json'))['results'][0]['attacks']
    for k in (6,7):
        r=T+k; b1=B[s].get((r,1)); b2=B[s].get((r,2))
        if not b1 or not b2: continue
        me=[u for u in b1['units'] if u['unit_id']==uid and u['transporting_by'] is None]
        if not me: continue
        mp=(me[0]['x'],me[0]['y'])
        after={u['unit_id']:(u['x'],u['y']) for u in b2['units']}
        for a in b1['units']:
            t=a['unit_type']
            if a['player_id']!=1 or t not in RANGE or a['transporting_by'] is not None: continue
            lo,hi=RANGE[t]
            if not lo<=L.dist((a['x'],a['y']),mp)<=hi: continue
            key=(s,r,a['unit_id'],uid)
            if key in seen: continue
            seen.add(key)
            shots=[x for x in ATK[s] if x['round']==r and x['player']==1 and x['attacker']==a['unit_id']]
            if any(x['defender']==uid for x in shots): res[(t,'この中戦車を撃った')]+=1
            elif shots:
                res[(t,'別の部隊を撃った')]+=1
                for x in shots: other[(t,ja(x['defender_type']))]+=1
            elif a['unit_id'] not in after: res[(t,'その手番に撃破された/消えた')]+=1
            elif after[a['unit_id']]!=(a['x'],a['y']): res[(t,'動いた（撃たず）')]+=1
            else: res[(t,'動かず撃たず')]+=1
for k,v in sorted(res.items()): print(k,v)
print('別に撃った相手:',dict(other))
