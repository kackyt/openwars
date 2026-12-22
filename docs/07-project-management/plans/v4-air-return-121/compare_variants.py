"""変種ごとの指標を、同じ条件・seedの基準版との差で比べる（observe.patch 適用版の出力が対象）。

使い方: python -X utf8 compare_variants.py <スイープの出力先>/games <基準の変種> <変種...>
「共通最終」は両版がともに続いていた最後のラウンド。区間は対局単位のブートストラップ95%区間。
"""
import json,sys,glob,os,random
from collections import Counter,defaultdict
import audit, io, contextlib
def load(path):
    r=json.load(open(path,encoding='utf8'))['results'][0]
    assert not r.get('error'),path
    side=1 if '_V4-V200_' in path else 2
    c=Counter()
    with contextlib.redirect_stdout(io.StringIO()):
        from pathlib import Path
        audit.audit(Path(path),c)
    funds={m['turn']:(m['p1_funds'],m['p2_funds']) for m in r['metrics']}
    asset={};props={}
    for s in r['strategic_history']:
        v={1:0,2:0}
        for u in s['units']: v[u['player_id']]+=u['cost']*u['hp']/100
        f=funds.get(s['turn'],(0,0))
        v[1]+=f[0];v[2]+=f[1]
        asset[s['turn']]=v[side]-v[3-side]
        p=Counter(q['owner'] for q in s['properties'])
        props[s['turn']]=p[side]-p[3-side]
    drops=[]; kinds={}; caps=Counter()
    for e in r['invasion_events']:
        if e['type']=='unit_produced':
            kinds[e['unit_id']]=e['unit_type']
            if e['player_id']==side and e['unit_type']=='輸送ヘリ': c['heli_built']+=1
        if e['type']=='unit_unloaded' and e['player_id']==side and kinds.get(e['transport_id'])=='輸送ヘリ': drops.append(e['turn'])
    tt=r['thinking_times']
    return dict(c=c,asset=asset,props=props,drops=drops,turns=r['turns'],result=r['result'],side=side,tt=tt)
def ci(x):
    if not x: return (0,0,0)
    rnd=random.Random(0); m=sum(x)/len(x)
    b=sorted(sum(rnd.choice(x) for _ in x)/len(x) for _ in range(2000))
    return m,b[50],b[1949]
if __name__=='__main__':
    root,base,*names=sys.argv[1:]
    files=sorted(glob.glob(f'{root}/{base}/*/seed*.json'))
    data={n:[load(f.replace(f'/{base}{os.sep}',f'/{n}{os.sep}')) for f in files] for n in [base]+names}
    maps=sorted({os.path.basename(os.path.dirname(f)).split('_V')[0] for f in files})
    for mp in maps+['計']:
        ix=[i for i,f in enumerate(files) if mp=='計' or os.path.basename(os.path.dirname(f)).startswith(mp+'_V')]
        print(f'\n## {mp} {len(ix)}局')
        for n in [base]+names:
            G=[data[n][i] for i in ix]; B=[data[base][i] for i in ix]
            t=sum((g['c'] for g in G),Counter())
            wins=sum(('P%d_Win'%g['side'])==g['result'] for g in G); mt=sum(g['result'].startswith('P%d_Win_'%g['side']) for g in G)
            same=[(sum(d<=min(g['turns'],b['turns']) for d in g['drops']),sum(d<=min(g['turns'],b['turns']) for d in b['drops'])) for g,b in zip(G,B)]
            print(f"{n:6} 勝{wins}+上限{mt}/{len(G)} 平均T{sum(g['turns'] for g in G)/len(G):.1f} 墜落{t['crash']} ヘリ墜落{t['輸送ヘリ']} 給油{t['refuel']} 再出発{t['depart']} 輸送ヘリ生産{t['heli_built']} 航空生産{t['built']} 降車{t['drop']} 同手番降車 {sum(a for a,_ in same)}/{sum(b for _,b in same)} 航空攻撃{t['attack']}")
            if n==base: continue
            out=[]
            for label,at in (('T10',10),('T15',15),('T20',20),('T30',30),('共通最終',99)):
                da=[];dp=[]
                for g,b in zip(G,B):
                    k=min(at,max(set(g['asset'])&set(b['asset'])))
                    if at!=99 and k<at: continue
                    da.append(g['asset'][k]-b['asset'][k]); dp.append(g['props'][k]-b['props'][k])
                m,l,h=ci(da); pm,pl,ph=ci(dp)
                out.append(f"  {label:5} n{len(da)} 純資産差 {m:+8.0f} [{l:+.0f},{h:+.0f}] 良{sum(x>0 for x in da)}/悪{sum(x<0 for x in da)}  拠点差 {pm:+.2f} [{pl:+.2f},{ph:+.2f}]")
            print('\n'.join(out))
