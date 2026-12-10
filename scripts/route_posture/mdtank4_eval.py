# P1 の手番 T+6, T+7 の初めに中戦車を射程に入れていた P1 の間接攻撃部隊ごとに、
# 同じ射程内にいた他の P2 部隊の数と、撃った相手を、見積もりと実際で並べる。
import json,re,sys,collections,statistics as st,os
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import layered as L
D=json.load(open('.tmp/route_posture/mdtank4.json'))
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
SN=collections.defaultdict(list); AN=collections.defaultdict(list)
SR=collections.Counter(); AR=collections.Counter()
seen=set()
for s,T,idx,uid,ev,hp,snap in D['sim']:
    if f'{s}_{T}_{uid}' not in D['actual']: continue
    if s not in B:
        B[s]=boards(s); ATK[s]=json.load(open(f'{RUN}/s{s}/seed0.json'))['results'][0]['attacks']
    nid=None
    for k,me,arts,p2 in snap:
        if k not in (6,7): continue
        # 見積もり
        if me and me[1]>0:
            mp=tuple(me[0])
            for t,p,h in arts:
                if t not in RANGE: continue
                lo,hi=RANGE[t]
                if not lo<=L.dist(tuple(p),mp)<=hi: continue
                others=[x for x in p2 if tuple(x[2])!=mp and lo<=L.dist(tuple(p),tuple(x[2]))<=hi]
                SN[t].append(len(others))
                shot=[e for e in ev if e['side']==1 and e['k'][1]==k and tuple(e['ipos'])==tuple(p)]
                SR[(t,'この中戦車を撃った' if shot else '撃っていない/別')]+=1
        # 実際
        r=T+k; b1=B[s].get((r,1))
        if not b1: continue
        mine=[u for u in b1['units'] if u['unit_id']==uid and u['transporting_by'] is None]
        if not mine: continue
        mp=(mine[0]['x'],mine[0]['y'])
        p2a=[u for u in b1['units'] if u['player_id']==2 and u['transporting_by'] is None and u['unit_id']!=uid]
        for a in b1['units']:
            t=a['unit_type']
            if a['player_id']!=1 or t not in RANGE or a['transporting_by'] is not None: continue
            lo,hi=RANGE[t]
            if not lo<=L.dist((a['x'],a['y']),mp)<=hi: continue
            others=[u for u in p2a if lo<=L.dist((a['x'],a['y']),(u['x'],u['y']))<=hi]
            AN[t].append(len(others))
            shots=[x for x in ATK[s] if x['round']==r and x['player']==1 and x['attacker']==a['unit_id']]
            AR[(t,'この中戦車を撃った' if any(x['defender']==uid for x in shots) else '撃っていない/別')]+=1
for t in RANGE:
    if SN[t]: print(f'{t}: 見積もり {len(SN[t])}件 射程内の他の P2 部隊 平均 {st.mean(SN[t]):.1f}（0体の件数 {sum(x==0 for x in SN[t])}）')
    if AN[t]: print(f'{t}: 実際   {len(AN[t])}件 射程内の他の P2 部隊 平均 {st.mean(AN[t]):.1f}（0体の件数 {sum(x==0 for x in AN[t])}）')
print('見積もり',dict(SR)); print('実際',dict(AR))
