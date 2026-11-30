# 診断用。人間ログを .tmp/human.jsonl、作業ディレクトリを .tmp/rt に置いて、リポジトリ直下から実行する（2026-11-30 の調査で使用）。
import json,sys,collections,re
sys.path.insert(0,'scripts/map42_analysis/reverse_turn'); sys.path.insert(0,'scripts/map42_analysis')
import breakthrough as b
DIRECT={'軽歩兵','重歩兵','装甲車','軽戦車','中戦車','重戦車','対空戦車'}
g=json.load(open('.tmp/rt/p2start.json'))['results'][0]
sh={h['turn']:h for h in g['strategic_history']}
def study(v, turns=range(5,14), seeds=range(1,13)):
    res=collections.Counter(); per_t=collections.defaultdict(collections.Counter); ex=[]
    for t in turns:
        for s in seeds:
            r=json.load(open(f'.tmp/rt/runs/{v}/t{t}-s{s}.json'))
            units={i:{"unit_id":i,"player_id":u['player_id'],"x":u['x'],"y":u['y'],"unit_type":u['unit_type'],"hp":u['hp']} for i,u in enumerate(sh[t]['units'])}
            at=lambda p:[k for k,u in units.items() if (u['x'],u['y'])==tuple(p)]
            for a in r['actions']:
                if not a['actor']: continue
                fr=tuple(a['actor'][0]['from']); to=tuple(a['actor'][0]['to'])
                me=[k for k in at(fr) if units[k]['player_id']==2]
                if not me: continue
                k=me[0]; u=units[k]
                if a['command'].startswith('Attack') and u['unit_type'] in DIRECT and a['hit']:
                    dpos=tuple(a['hit'][0]['pos'])
                    if b.dist(to,dpos)==1:
                        occ={(w['x'],w['y']):w for kk,w in units.items() if kk!=k}
                        reach=b.reachable(dict(u),occ)|{fr}
                        tiles=[q for q in b.neighbors(*dpos) if q in reach and q not in occ]
                        if to in tiles:
                            best=max(b.defense[b.terrain[q]] for q in tiles)
                            tag='最も防御の高いマス' if b.defense[b.terrain[to]]==best else '防御の低いマス'
                            res[tag]+=1; per_t[t][tag]+=1
                            if tag=='防御の低いマス' and s==1: ex.append((t,u['unit_type'][:3],fr,to,b.terrain[to],dpos,[(q,b.terrain[q]) for q in tiles]))
                        else: res['（判定外）']+=1
                # 盤面の更新
                if a['command'].startswith('Merge'):
                    units.pop(k)
                else:
                    u['x'],u['y']=to
                for h in a['hit']:
                    if h['hp'][1]==0:
                        for kk in at(h['pos']):
                            if units[kk]['player_id']==1: units.pop(kk)
                u2=units.get(k)
                if u2 is not None and a['actor'][0]['hp']==0: units.pop(k)
    return res,per_t,ex
res,per_t,ex=study(sys.argv[1])
print(sys.argv[1],{k:round(v/12,1) for k,v in res.items()},'（1局あたり）')
for t in sorted(per_t): print('  T',t,{k:round(v/12,1) for k,v in per_t[t].items()})
for x in ex[:20]: print('  例(seed1)',x)
