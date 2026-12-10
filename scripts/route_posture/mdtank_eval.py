# mdtank.json の内訳を集計する。金額は中戦車1体あたりの平均。
import json,sys,collections,statistics as st,os
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import layered as L
D=json.load(open('.tmp/route_posture/mdtank.json'))
COST={k:int(v['コスト']) for k,v in L.UNIT.items()}
def ja(t): return L.EN_TO_JA.get(t,t)
MD=COST['中戦車']; CAP1=(11,4)
S=collections.defaultdict(float); A=collections.defaultdict(float)
n=0
for s,T,idx,uid,ev,hp in D['sim']:
    key=f'{s}_{T}_{uid}'
    if key not in D['actual']: continue
    n+=1
    # 見積もり
    nid=None
    for e in ev:
        if e['side']==2: nid=e['i']
        elif nid is None: nid=e['j']
    for e in ev:
        if e['side']==2:
            S['自分の攻撃 回数']+=1; S['与えた']+=e['va']; S[f"反撃: 相手 {e['tj']}"]+=e['vc']; S['反撃 計']+=e['vc']
        else:
            kind='直接' if e['d']==1 else '間接'
            S['攻撃された 回数']+=1; S[f"攻撃された: {e['ti']}（{kind}）"]+=e['va']; S['攻撃された 計']+=e['va']
            S[f"攻撃された手番 P1-{e['k'][1]}"]+=e['va']
            S[f"攻撃された位置 P1首都から{min(L.dist(tuple(e['jpos']),CAP1),9)}"]+=e['va']
    S['撃破された']+=hp<=0
    # 実際
    dead=False
    for a in D['actual'][key]:
        if a['player']==2:
            A['自分の攻撃 回数']+=1
            A['与えた']+=COST[ja(a['defender_type'])]*(a['defender_hp_before']-a['defender_hp_after'])/100
            c=MD*(a['attacker_hp_before']-a['attacker_hp_after'])/100
            A[f"反撃: 相手 {ja(a['defender_type'])}"]+=c; A['反撃 計']+=c
            dead|=a['attacker_hp_after']<=0
        else:
            dd=L.dist(tuple(a['attacker_at'][:2]),tuple(a['defender_at'][:2]))
            kind='直接' if dd==1 else '間接'
            v=MD*(a['defender_hp_before']-a['defender_hp_after'])/100
            A['攻撃された 回数']+=1; A[f"攻撃された: {ja(a['attacker_type'])}（{kind}）"]+=v; A['攻撃された 計']+=v
            A[f"攻撃された手番 P1-{a['round']-int(key.split('_')[1])}"]+=v
            A[f"攻撃された位置 P1首都から{min(L.dist(tuple(a['defender_at'][:2]),CAP1),9)}"]+=v
            dead|=a['defender_hp_after']<=0
    A['撃破された']+=dead
print(f'中戦車 {n}体（西へ向かった生産部隊、生産の翌手番から7手番）')
keys=sorted(set(S)|set(A),key=lambda k:(k.split(':')[0].split(' ')[0],-(S.get(k,0)+A.get(k,0))))
for k in keys:
    a=S.get(k,0)/n; b=A.get(k,0)/n
    if '回数' in k or '撃破' in k: print(f'{k:40s} 見積もり {a:6.2f}  実際 {b:6.2f}')
    else: print(f'{k:40s} 見積もり {a/1000:6.2f}k 実際 {b/1000:6.2f}k')
