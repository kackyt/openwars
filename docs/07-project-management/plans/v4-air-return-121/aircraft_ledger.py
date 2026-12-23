"""航空機の収支（1局）：与えた損害 − 反撃 − 燃料切れで失った価値 − 敵の攻撃で失った価値。墜落の数でなく、これで版を比べる。

使い方: compare_settings.py と同じ（RUNS と VS を指定し、引数は seed下限 seed上限）。
"""
import os,pickle,sys
from collections import defaultdict
import crash_history as T
from compare_settings import VS,boot,load,one
FT={'戦闘ヘリ','軽戦闘機','重戦闘機','爆撃機'}
def ld(root):
    c=root+'/ledger.pkl'
    if os.path.exists(c): return pickle.load(open(c,'rb'))
    (name,events,row),=T.units(root); s=T.side(name); ev=row['invasion_events']; g=one(root)
    a=[(e['turn'],e['damage_value_dealt'],e['counter_value_received']) for e in ev if e['type']=='unit_attacked' and e['attacker_player_id']==s and e['attacker_unit_type'] in FT]
    b=[(e['turn'],e['damage_value_dealt'],e['counter_value_received']) for e in ev if e['type']=='unit_attacked' and e['attacker_player_id']!=s and e['defender_unit_type'] in FT]
    cost={x[1]:x[2] for x in g['prod']}; c_=[(x[0],cost.get(x[2],0)*(g['pos'].get((x[1],x[0])) or (0,0,0,100))[3]/100) for x in g['crash'] if x[2]!='輸送ヘリ']
    o=dict(a=a,b=b,c=c_,turns=row['turns']); pickle.dump(o,open(c,'wb')); return o
if __name__=='__main__':
    from concurrent.futures import ProcessPoolExecutor
    lo,hi=int(sys.argv[1]),int(sys.argv[2]); d=load(lo,hi); ks=sorted(set.intersection(*(set(d[v]) for v in VS)))
    with ProcessPoolExecutor(2) as ex: G={v:dict(zip(ks,ex.map(ld,[d[v][k] for k in ks]))) for v in VS}
    cap={k:min(G[v][k]['turns'] for v in VS)-1 for k in ks}; cl=lambda k:k.rsplit('_',1)[0]
    M=[('与',lambda g,t:sum(x[1] for x in g['a'] if x[0]<=t)),('反撃',lambda g,t:-sum(x[2] for x in g['a'] if x[0]<=t)),('燃料切れ',lambda g,t:-sum(x[1] for x in g['c'] if x[0]<=t)),('敵の攻撃',lambda g,t:-sum(x[1]-x[2] for x in g['b'] if x[0]<=t))]
    tot=lambda g,t:sum(f_(g,t) for _,f_ in M)
    print('局',len(ks))
    for v in VS:
        z=defaultdict(list)
        for k in ks: z[cl(k)].append(tot(G[v][k],cap[k])-tot(G[VS[0]][k],cap[k]))
        m,l,h=boot(z,1000); print(f'{v:7}',' '.join(f"{n}{sum(f_(G[v][k],cap[k]) for k in ks)/len(ks)/1000:+.1f}" for n,f_ in M),f"= 収支{sum(tot(G[v][k],cap[k]) for k in ks)/len(ks)/1000:+.1f}千 {VS[0]}との差{m/1000:+.1f}[{l/1000:+.1f}〜{h/1000:+.1f}]")
