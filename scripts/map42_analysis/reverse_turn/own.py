import json,statistics as st,sys,collections
d=sys.argv[1]; label=sys.argv[2]
log=json.load(open('../../human-branch/p2start.json',encoding='utf8'))
hist={x['turn']:x for x in log['results'][0]['strategic_history']}
# 人間ログの次の P1 手番開始時の自軍（＝人間の手番終了後の自軍。生産直後の部隊を含む）
real={}
for l in open('../../battle_map42_v200_vs_human.jsonl',encoding='utf8'):
    e=json.loads(l)
    if e['event']=='TurnSnapshot' and e['player']==1: real[e['turn']]=[u for u in e['units'] if u['player']==2]
for t in range(14,8,-1):
    start=[u for u in hist[t]['units'] if u['player_id']==2]
    def stat(rows):
        out=[]
        for r in rows:
            own=[u for u in r['units_after'] if u[0]==2]
            # 手番開始時から存在した部隊（生産で増えた部隊は工場の位置にいるHP100。厳密には数えにくいので総数とHP合計の差で見る）
            out.append((len(own),sum(u[4] for u in own),sum(1 for u in own if u[3]>=8),sum(1 for u in own if u[4]<50)))
        return [st.mean(x[i] for x in out) for i in range(4)]
    off=[json.loads(open(f'seeds/t{t}-s{s}-m0.txt',encoding='utf8').read()[6:]) for s in range(1,13)]
    new=[json.loads(open(f'{d}/t{t}-s{s}-{label}.txt',encoding='utf8').read()[6:]) for s in range(1,13)]
    ru=real.get(t+1,[])
    print(f"T{t} start own={len(start)} HP={sum(u['hp'] for u in start)} | human(log) n={len(ru)} HP={sum(u['hp'] for u in ru)} y>=8={sum(1 for u in ru if u['y']>=8)} hp<50={sum(1 for u in ru if u['hp']<50)}")
    for name,rows in (('OFF',off),('NEW',new)):
        n,hp,adv,weak=stat(rows)
        print(f"    {name}: n={n:.1f} HP={hp:.0f} y>=8={adv:.2f} hp<50={weak:.2f}")
