# 西へ向かった生産の中戦車について、P1 の手番の初めに P1 の間接攻撃（重自走砲・砲台）の射程に入っていたかを、
# 見積もりと実際で手番ごとに並べる。間接攻撃は動いた後に撃てないので、手番の初めの位置で射程に入っていなければ撃たれない。
import json,re,sys,collections,statistics as st,os
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import layered as L
D=json.load(open('.tmp/route_posture/mdtank2.json'))
RUN='.tmp/art20/kc1b_dbg'
CAP1=(11,4)
RANGE={'重自走砲':(3,5),'砲台':(3,6)}
def p1boards(s):
    b={}
    for l in open(f'{RUN}/s{s}/seed0.log'):
        m=re.match(r'BOARD T(\d+) P1 (.*)',l)
        if m: b[int(m.group(1))]=json.loads(m.group(2))
    return b
B={}
def exposed(pos,arts,kind):
    lo,hi=RANGE[kind]
    return any(t==kind and lo<=L.dist(tuple(pos),tuple(p))<=hi for t,p,hp in arts)
S=collections.defaultdict(lambda:collections.Counter()); A=collections.defaultdict(lambda:collections.Counter())
SD=collections.defaultdict(list); AD=collections.defaultdict(list)
for s,T,idx,uid,ev,hp,snap in D['sim']:
    key=f'{s}_{T}_{uid}'
    if key not in D['actual']: continue
    if s not in B: B[s]=p1boards(s)
    hit_s=collections.Counter(); hit_a=collections.Counter()
    for e in ev:
        if e['side']==1 and e['ti'] in RANGE: hit_s[(e['k'][1],e['ti'])]+=1
    for a in D['actual'][key]:
        if a['player']==1 and L.EN_TO_JA.get(a['attacker_type'],a['attacker_type']) in RANGE:
            hit_a[(a['round']-T,L.EN_TO_JA.get(a['attacker_type'],a['attacker_type']))]+=1
    for k,me,arts in snap:
        c=S[k]
        if me and me[1]>0:
            c['生存']+=1; SD[k].append(L.dist(tuple(me[0]),CAP1))
            for kind in RANGE:
                c[f'{kind}の射程内']+=exposed(me[0],arts,kind); c[f'{kind}に撃たれた']+=hit_s[(k,kind)]>0
        c['P1重自走砲の数']+=sum(t=='重自走砲' for t,p,h in arts)
        c['盤面数']+=1
        bd=B[s].get(T+k)
        if bd is None: continue
        c2=A[k]; c2['盤面数']+=1
        arts_a=[(u['unit_type'],(u['x'],u['y']),u['hp']) for u in bd['units'] if u['player_id']==1 and u['unit_type'] in RANGE and u['transporting_by'] is None]
        c2['P1重自走砲の数']+=sum(t=='重自走砲' for t,p,h in arts_a)
        mine=[u for u in bd['units'] if u['unit_id']==uid and u['transporting_by'] is None]
        if mine:
            u=mine[0]; c2['生存']+=1; AD[k].append(L.dist((u['x'],u['y']),CAP1))
            for kind in RANGE:
                c2[f'{kind}の射程内']+=exposed((u['x'],u['y']),arts_a,kind); c2[f'{kind}に撃たれた']+=hit_a[(k,kind)]>0
print('P1の手番 | 生存(見/実) | P1首都からの距離平均(見/実) | 重自走砲の射程内(見/実) | 重自走砲に撃たれた(見/実) | 砲台の射程内 | 砲台に撃たれた | 盤上のP1重自走砲の数平均(見/実)')
for k in range(1,8):
    a=S[k]; b=A[k]
    print(f"T+{k} | {a['生存']}/{b['生存']} | {st.mean(SD[k]) if SD[k] else 0:.1f}/{st.mean(AD[k]) if AD[k] else 0:.1f} | {a['重自走砲の射程内']}/{b['重自走砲の射程内']} | {a['重自走砲に撃たれた']}/{b['重自走砲に撃たれた']} | {a['砲台の射程内']}/{b['砲台の射程内']} | {a['砲台に撃たれた']}/{b['砲台に撃たれた']} | {a['P1重自走砲の数']/max(1,a['盤面数']):.1f}/{b['P1重自走砲の数']/max(1,b['盤面数']):.1f}")
