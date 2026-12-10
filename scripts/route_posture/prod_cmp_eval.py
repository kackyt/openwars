# 生産の振り向け先の比較（layered_prod.py の結果）を、人間ログ由来の正解と照合する。
import json,sys,collections
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import os  # リポジトリ直下から実行する
from judge import label_turns, decisions
path=sys.argv[1]; run='kc1b_dbg'
R=json.load(open(path))
by=collections.defaultdict(dict)
for s,T,res in R: by[s][T]=res
tot=collections.Counter(); lines=[]
for s in sorted(by):
    Rw,sw=label_turns(f'.tmp/art20/{run}/s{s}/seed0.json')
    D=decisions(f'.tmp/art20/{run}/s{s}/seed0.log')
    line=''
    for T in sorted(by[s]):
        res=by[s][T]
        mW=res['W'][1]-res['W'][0]; mN=res['N'][1]-res['N'][0]
        ch='W' if mW>mN else 'N' if mN>mW else '='
        lab='N' if sw is not None and T-1>=sw else 'W'
        ai=D.get(T,('-',{}))[0]
        tot['件']+=1; tot[f'正解{lab}']+=1
        tot['新:一致']+=ch==lab; tot[f'新:正解{lab}で{ch}']+=1
        tot['AI:一致']+=ai==lab
        line+=(ch if ch==lab else ch.lower())
        tot['限界W合計']+=mW; tot['限界N合計']+=mN
    lines.append(f's{s:2d} 切替T{sw} T{min(by[s])}..: {line}')
print('\n'.join(lines))
n=tot['件']
print(f"件 {n}  正解=西 {tot['正解W']} / 正解=北東 {tot['正解N']}")
print(f"新しい比較の一致 {tot['新:一致']}/{n}  内訳:", {k:v for k,v in tot.items() if k.startswith('新:正解')})
print(f"今の AI の主戦場の一致 {tot['AI:一致']}/{n}")
print(f"生産を足した限界の価値の平均: 西 {tot['限界W合計']/n/1000:.1f}k 北東 {tot['限界N合計']/n/1000:.1f}k")
