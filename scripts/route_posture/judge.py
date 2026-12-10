# 進軍路の判断を手番ごとに人間ログ由来の正解と照合する。
# 正解: 西を取り切る（西の P1 初期6拠点のうち P2 が5以上、かつ西の P1 戦力が15k以下）までは主戦場=西、
#       西は攻め・北東は守り。取り切った手番以降は生産を北東へ向け（主戦場=北東）、北東も攻める。
#       切替後も西の攻勢は緩めない: 西は攻めのまま、西の部隊は北東へ回さず自陣へも引き揚げない
#       （人間ログ T28-34: 西にいた部隊の価値の 90% が西に留まり 6% が P1 中央へ攻め込み、北東へ 0%、自陣へ 0%）。
# 判定は手番 T の判断を、手番 T-1 の終わりの盤面から決めた正解と比べる。T2〜T33。
import json,re,sys,collections,os
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from west_state import rows
from west_keep import keep
PT=re.compile(r'GridPosition \{ x: (\d+), y: (\d+) \}')
def route_of(x): return 'W' if x<=12 else 'N'
def decisions(log):
    out={}; anchors=None
    for l in open(log):
        if l.startswith('ROUTE_POSTURE_INPUT'):
            anchors=[int(m.group(1)) for m in PT.finditer(l.split('enemy=')[0])]
        elif l.startswith('ROUTE_ORDERS P2'):
            t=int(re.search(r' T(\d+) ',l).group(1))
            m=re.search(r'main=(Some\(GridPosition \{ x: (\d+), y: (\d+) \}\)|None)',l)
            main='S' if m.group(1)=='None' else route_of(int(m.group(2)))
            orders=re.findall(r'RouteOrder \{ key_point: GridPosition \{ x: (\d+), y: (\d+) \}, defend: (true|false)',l)
            stance={}
            for i,(x,y,d) in enumerate(orders):
                r=route_of(anchors[i]) if anchors and i<len(anchors) else route_of(int(x))
                stance[r]='守' if d=='true' else '攻'
            out[t]=(main,stance)
    return out
def label_turns(path):
    R=rows(path); sw=None
    for t in sorted(R):
        if R[t][0]>=5 and R[t][2]<=15: sw=t; break
    return R,sw
def judge(v,seeds,verbose=False):
    tot=collections.Counter(); per=[]
    for s in seeds:
        D=decisions(f'.tmp/art20/{v}/s{s}/seed0.log')
        R,sw=label_turns(f'.tmp/art20/{v}/s{s}/seed0.json')
        c=collections.Counter(); line=''
        for t in range(2,34):
            lab='N' if sw is not None and t-1>=sw else 'W'
            main,st=D.get(t,('-',{}))
            c['手番']+=1; c[f'正解{lab}']+=1
            ok=main==lab; c['主戦場一致']+=ok
            if not ok: c[f'正解{lab}で{main}']+=1
            if st.get('W')=='守': c['西が守り']+=1
            if lab=='W' and st.get('N')=='攻': c['切替前に北東を攻め']+=1
            if lab=='N' and st.get('N')=='守': c['切替後に北東が守り']+=1
            if lab=='N' and st.get('W')!='攻': c['切替後に西が攻めでない']+=1
            line+=main if ok else main.lower()
        if sw is not None:
            k=keep(f'.tmp/art20/{v}/s{s}/seed0.json',sw)
            for z,val in k.items(): c['切替後の西部隊→'+z]+=val
        per.append((s,sw,line,c)); tot+=c
    if verbose:
        print('seed 切替(正解) 手番T2..T33の主戦場（大文字=一致, 小文字=不一致, w西 n北東 s分散 -なし）')
        for s,sw,line,c in per: print(f'{s:3d}  T{sw}  {line}  一致{c["主戦場一致"]}/{c["手番"]} 西守{c["西が守り"]}')
        print(v, '主戦場の一致', f"{tot['主戦場一致']}/{tot['手番']} ({100*tot['主戦場一致']/tot['手番']:.0f}%)",
          '| 正解=西', tot['正解W'], '→ 分散', tot['正解WでS'], '北東', tot['正解WでN'], 'なし', tot['正解Wで-'],
          '| 正解=北東', tot['正解N'], '→ 分散', tot['正解NでS'], '西', tot['正解NでW'], 'なし', tot['正解Nで-'],
          '| 西が守り', tot['西が守り'], '| 切替前に北東を攻め', tot['切替前に北東を攻め'], '| 切替後に北東が守り', tot['切替後に北東が守り'], '| 切替後に西が攻めでない', tot['切替後に西が攻めでない'])
    kt=sum(tot[k] for k in tot if k.startswith('切替後の西部隊→'))
    print('   切替後に西にいた部隊の次手番の居場所(価値の割合):', {k[len('切替後の西部隊→'):]:f"{100*tot[k]/max(1,kt):.0f}%" for k in sorted(tot) if k.startswith('切替後の西部隊→')})
if __name__=='__main__':
    judge(sys.argv[1], range(1,17), verbose=True)
