import os as _os, sys as _sys
HERE = _os.path.dirname(_os.path.abspath(__file__))
OUT = _os.path.join(_os.getcwd(), '.tmp', 'artillery_destination')
_os.makedirs(OUT, exist_ok=True)
if HERE not in _sys.path:
    _sys.path.insert(0, HERE)
import sys,json
exec(open(_os.path.join(HERE,'dest_unify2.py'),encoding='utf8').read().split("FORMS={")[0])
A=lambda f,c:(-f['progress'],) if f['detour']<=1 and f['de']<=1 else None
U3=lambda f,c:(f['cover_fwd_route'],1 if zones(c) else 0,f['fwd']) if sec(f) and f['cover_fwd_route']>=0 and f['flow1_v']>0 else None
Z2=lambda f,c:(keyrank(c),f['fwd']) if zones(c) and f['flow1_v']>0 and sec(f) else None
def switch(primary,fallback):
    # 主の式に候補が1つでもあれば主の式、無ければ控えの式で並べる
    def rank_items(s):
        cells=[(f,tuple(map(int,k.split(',')))) for k,f in s['feats'].items()]
        items=[(primary(f,c),c,f) for f,c in cells]; items=[(v,c,f) for v,c,f in items if v is not None]
        if not items:
            items=[(fallback(f,c),c,f) for f,c in cells]; items=[(v,c,f) for v,c,f in items if v is not None]
        return [(v+(-f['turns'],),c) for v,c,f in items]
    return rank_items
def evaluate2(FORMS,path,show):
    S=json.load(open(path,encoding='utf8'))
    for name,rk in FORMS.items():
        out=[];ch=[]
        for s in S:
            drop=tuple(s['drop']); items=rk(s)
            h=[v for v,c in items if dist(c,drop)<=1]
            if not h: out.append(None); continue
            out.append(sum(1 for v,c in items if v>max(h))+1); ch.append((len(items)+1)/(len(h)+1))
        o=[r for s,r in zip(S,out) if s['lt']<4]; e=[r for s,r in zip(S,out) if 4<=s['lt']<19]; l=[r for s,r in zip(S,out) if s['lt']>=19]
        g=lambda xs:f"1位{sum(1 for r in xs if r==1)} 3位以内{sum(1 for r in xs if r and r<=3)} 外{sum(1 for r in xs if r is None)}/{len(xs)}"
        print(f"  {name}: 開幕 {g(o)} | 序盤 {g(e)} | T19以降 {g(l)} | 全体3位以内{sum(1 for r in out if r and r<=3)}/{len(out)} 1位{sum(1 for r in out if r==1)} | 無作為{sum(ch)/max(1,len(ch)):.1f}位")
        if show: print('       ',out)
none=lambda f,c:None
FORMS={'A のみ':switch(A,none),'U3 のみ':switch(U3,none),'Z2 のみ':switch(Z2,none),
       '接触あり→A／なし→Z2':switch(A,Z2),'接触あり→U3（Aの候補がある局面）／なし→Z2':None}
def u3_or_z2(s):
    cells=[(f,tuple(map(int,k.split(',')))) for k,f in s['feats'].items()]
    if any(A(f,c) is not None for f,c in cells): return switch(U3,none)(s)
    return switch(Z2,none)(s)
FORMS['接触あり→U3（Aの候補がある局面）／なし→Z2']=u3_or_z2
print('== 積んだ手番'); evaluate2(FORMS,_os.path.join(OUT,'dest_features.json'),True)
print('== 運搬中の全手番'); evaluate2(FORMS,_os.path.join(OUT,'dest_features_all.json'),False)
print('==== 接触＝敵から1マス以内かつ前衛から1マス以内のマスがある')
def contact(s): return any(f['de']<=1 and f['dd']<=1 for f in s['feats'].values())
def by_contact(p,q):
    return lambda s: switch(p,none)(s) if contact(s) else switch(q,none)(s)
A3=lambda f,c:(-f['progress'],) if f['detour']<=1 and f['de']<=1 and f['dd']<=3 else None
F2={'接触あり→A／なし→Z2':by_contact(A,Z2),'接触あり→U3／なし→Z2':by_contact(U3,Z2),'接触あり→A(前衛3マス内)／なし→Z2':by_contact(A3,Z2)}
S=json.load(open(_os.path.join(OUT,'dest_features.json'),encoding='utf8'))
print('接触の判定（積んだ手番）:',[(s['gun'],s['lt'],contact(s)) for s in S])
print('== 積んだ手番'); evaluate2(F2,_os.path.join(OUT,'dest_features.json'),True)
print('== 運搬中の全手番'); evaluate2(F2,_os.path.join(OUT,'dest_features_all.json'),False)
