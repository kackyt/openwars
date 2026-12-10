# 既にいる西の部隊が削った量を、相手の兵種・相手の出どころ（判断時にいた P1 部隊か、その後の生産か）・手番で分け、
# 見積もり2通り（top / repeat6）と実際を並べる。金額は1判断あたりの平均。
import json,sys,collections,os
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import layered as L, prod_split as S
R=json.load(open('.tmp/route_posture/dealt_why.json'))
COST={k:int(v['コスト']) for k,v in L.UNIT.items()}
def ja(t): return L.EN_TO_JA.get(t,t)
tab={m:collections.Counter() for m in ('top','repeat6','実際')}
n=0; P={}
for s,T,acting,out in R:
    if s not in P: P[s]=S.parse(s)
    boards,buy,ru,frs,atk=P[s]
    n+=1; ids=set(acting)
    exist={u['unit_id'] for u in boards[T]['units']}
    for m in ('top','repeat6'):
        c=tab[m]
        for e in out[m]['ev']:
            if e['side']==2:
                c['削った 計']+=e['va']; c['攻撃回数']+=1
                c[f"削った 相手:{e['tj']}"]+=e['va']
                c['削った 相手=判断時にいた部隊' if e['j']>=0 else '削った 相手=その後の生産']+=e['va']
                c[f"削った 手番P2-{e['k'][1]}"]+=e['va']
                if e['j']<0: c['その後の生産を攻撃した回数']+=1
            else:
                c['削られた 計']+=e['va']
                c['削られた 相手=判断時にいた部隊' if e['i']>=0 else '削られた 相手=その後の生産']+=e['va']
    c=tab['実際']
    for a in atk:
        r=a['round']
        if a['player']==2 and T<=r<=T+7 and a['attacker'] in ids:
            v=COST[ja(a['defender_type'])]*(a['defender_hp_before']-a['defender_hp_after'])/100
            c['削った 計']+=v; c['攻撃回数']+=1; c[f"削った 相手:{ja(a['defender_type'])}"]+=v
            c['削った 相手=判断時にいた部隊' if a['defender'] in exist else '削った 相手=その後の生産']+=v
            c[f"削った 手番P2-{r-T}"]+=v
            if a['defender'] not in exist: c['その後の生産を攻撃した回数']+=1
        if a['player']==1 and T+1<=r<=T+7 and a['defender'] in ids:
            v=COST[ja(a['defender_type'])]*(a['defender_hp_before']-a['defender_hp_after'])/100
            c['削られた 計']+=v
            c['削られた 相手=判断時にいた部隊' if a['attacker'] in exist else '削られた 相手=その後の生産']+=v
print(f'{n}件（西の既にいる部隊、P2 の手番 T..T+7）')
keys=sorted(set().union(*tab.values()),key=lambda k:(k.split(' ')[0],-tab['実際'][k]-tab['top'][k]))
print(f"{'':34s} {'前(top)':>9s} {'今回(repeat6)':>13s} {'実際':>9s}")
for k in keys:
    if '回数' in k: print(f"{k:34s} {tab['top'][k]/n:9.1f} {tab['repeat6'][k]/n:13.1f} {tab['実際'][k]/n:9.1f}")
    else: print(f"{k:34s} {tab['top'][k]/n/1000:8.1f}k {tab['repeat6'][k]/n/1000:12.1f}k {tab['実際'][k]/n/1000:8.1f}k")
