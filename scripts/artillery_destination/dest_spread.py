import os as _os, sys as _sys
HERE = _os.path.dirname(_os.path.abspath(__file__))
OUT = _os.path.join(_os.getcwd(), '.tmp', 'artillery_destination')
_os.makedirs(OUT, exist_ok=True)
if HERE not in _sys.path:
    _sys.path.insert(0, HERE)
import sys,json
from hexlib import dist
from site_features import terrain,W,H
BR=[(x,y) for y in range(H) for x in range(W) if terrain((x,y))=='橋']
PR=[(x,y) for y in range(H) for x in range(W) if terrain((x,y)) in ('都市','工場','首都')]
GUNOK=('都市','工場','首都','平地','道路','橋')
def zones(c): return [('橋',b) for b in BR if dist(c,b)<=2]+[('拠点',p) for p in PR if dist(c,p)<=1]
def held_zones(guns):
    h=set()
    for g in guns: h.update(zones(g))
    return h
RMIN,RMAX=3,6
def evaluate(FORMS,path,show):
    S=json.load(open(path,encoding='utf8'))
    for name,fn in FORMS.items():
        out=[];ch=[]
        for s in S:
            drop=tuple(s['drop']); held=held_zones([tuple(g) for g in s['own_guns']])
            items=[]
            for k,f in s['feats'].items():
                c=tuple(map(int,k.split(',')))
                v=fn(f,c,held)
                if v is not None: items.append((v+(-f['turns'],),c))
            h=[v for v,c in items if dist(c,drop)<=1]
            if not h: out.append(None); continue
            out.append(sum(1 for v,c in items if v>max(h))+1); ch.append((len(items)+1)/(len(h)+1))
        o=[r for s,r in zip(S,out) if s['lt']<4]; e=[r for s,r in zip(S,out) if 4<=s['lt']<19]; l=[r for s,r in zip(S,out) if s['lt']>=19]
        g=lambda xs:f"1位{sum(1 for r in xs if r==1)} 3位以内{sum(1 for r in xs if r and r<=3)} 外{sum(1 for r in xs if r is None)}/{len(xs)}"
        allr=[r for r in out if r]
        print(f"  {name}: 開幕 {g(o)} | 序盤 {g(e)} | T19以降 {g(l)} | 全体3位以内{sum(1 for r in allr if r<=3)}/{len(out)} | 無作為{sum(ch)/max(1,len(ch)):.1f}位")
        if show: print('       ',out)
sec=lambda f:f['t_own']<=f['t_en']
free=lambda c,held:any(z not in held for z in zones(c))
FORMS={
 'A  経路上で最初に敵と接する':lambda f,c,h:(-f['progress'],) if f['detour']<=1 and f['de']<=1 else None,
 'Z  要衝に立つ・取られない・最も前':lambda f,c,h:(f['fwd'],) if zones(c) and f['flow1_v']>0 and sec(f) else None,
 "Z' Z かつ 他の砲台が押さえていない要衝":lambda f,c,h:(f['fwd'],) if zones(c) and free(c,h) and f['flow1_v']>0 and sec(f) else None,
 "Z'' Z' 敵進路の条件なし":lambda f,c,h:(f['fwd'],) if zones(c) and free(c,h) and sec(f) else None,
}
print('== 積んだ手番'); evaluate(FORMS,_os.path.join(OUT,'dest_features.json'),True)
print('== 運搬中の全手番'); evaluate(FORMS,_os.path.join(OUT,'dest_features_all.json'),False)
