import json,sys,statistics as st,collections
d0=sys.argv[1]
# 人間の実ログでの手番後の敵残存
real={}
for l in open('battle_map42_v200_vs_human.jsonl',encoding='utf8'):
    e=json.loads(l)
    if e['event']=='TurnSnapshot' and e['player']==1: real[e['turn']]=sum(1 for u in e['units'] if u['player']==1)
for t in range(14,8,-1):
    res=[json.loads(open(f'{d0}/t{t}-s{s}.json',encoding='utf8').read()) for s in range(1,13)]
    ea=[r['enemies_after'] for r in res]
    st_c=collections.Counter(a['status'] for r in res for a in r['actions'])
    # 決定的な撃破（最小乱数でも撃破）/乱数依存の撃破
    sure=risky=0
    r=res[0]
    for a in r['actions']:
        dt=a.get('detail') or {}
        if 'base' in dt:
            if dt['base']>=dt['hp_before']: sure+=1
            elif dt['base']+10>=dt['hp_before']: risky+=1
    print(f"T{t}: human_real_next={real.get(t+1,'-')} replay enemies_after={ea} mean={st.mean(ea):.2f} status={dict(st_c)} seed1: sure_kill={sure} rng_kill_possible={risky}")
