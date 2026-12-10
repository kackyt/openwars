# prod_split_r6.json から、西へ向かった生産の中戦車の削られた量の内訳を見積もりと実際で並べる（mdtank_eval と同じ数え方）。
import json,sys,os,collections,statistics as st
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import layered as L, prod_split as S
R=json.load(open(os.environ.get('IN','.tmp/route_posture/prod_split_r6.json'))); est={(s,T):o for s,T,o in R}
COST={k:int(v['コスト']) for k,v in L.UNIT.items()}
def ja(t): return L.EN_TO_JA.get(t,t)
MD=COST['中戦車']
Sx=collections.Counter(); Ax=collections.Counter(); n=0
for s in range(1,17):
    boards,buy,ru,frs,atk=S.parse(s)
    for T in sorted(ru):
        if (s,T) not in est: continue
        o=est[(s,T)]['1']
        old={u['unit_id'] for u in boards[T]['units']}
        new=[u for u in boards[T+1]['units'] if u['player_id']==2 and u['unit_id'] not in old]
        for idx,(t,site) in enumerate(buy[T]):
            if t!='中戦車': continue
            m=[u for u in new if (u['x'],u['y'])==site and S.ja(u['unit_type'])==t]
            if not m: continue
            uid=m[0]['unit_id']; dest=None
            for k in range(1,8):
                for sd,i,rr,rs in ru.get(T+k) or []:
                    if sd=='O' and i==uid and not rs: dest=rr
            if dest!=1 or str(idx) not in o['pkg_ev']: continue
            n+=1
            for e in o['pkg_ev'][str(idx)]:
                if e['side']==2: Sx['反撃']+=e['vc']; Sx['与えた']+=e['va']
                else: Sx['攻撃された 計']+=e['va']; Sx[f"攻撃された: {e['ti']}"]+=e['va']
            Sx['撃破']+=o['pkg_hp'][str(idx)]<=0
            dead=False
            for a in atk:
                if not T+1<=a['round']<=T+7: continue
                if a['player']==2 and a['attacker']==uid:
                    Ax['与えた']+=COST[ja(a['defender_type'])]*(a['defender_hp_before']-a['defender_hp_after'])/100
                    Ax['反撃']+=MD*(a['attacker_hp_before']-a['attacker_hp_after'])/100; dead|=a['attacker_hp_after']<=0
                if a['player']==1 and a['defender']==uid:
                    v=MD*(a['defender_hp_before']-a['defender_hp_after'])/100
                    Ax['攻撃された 計']+=v; Ax[f"攻撃された: {ja(a['attacker_type'])}"]+=v; dead|=a['defender_hp_after']<=0
            Ax['撃破']+=dead
print(f'中戦車 {n}体')
for k in sorted(set(Sx)|set(Ax),key=lambda k:-(Sx[k]+Ax[k])):
    if k=='撃破': print(f'{k:28s} 見積もり {Sx[k]/n:.2f} 実際 {Ax[k]/n:.2f}')
    else: print(f'{k:28s} 見積もり {Sx[k]/n/1000:5.2f}k 実際 {Ax[k]/n/1000:5.2f}k')
