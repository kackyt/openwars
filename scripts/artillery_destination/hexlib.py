def cube(x,y):
    q=x-(y-(y&1))//2; return q,y,-q-y
def dist(a,b):
    A=cube(*a);B=cube(*b); return (abs(A[0]-B[0])+abs(A[1]-B[1])+abs(A[2]-B[2]))//2
NONDIRECT=('砲台','補給輸送車','ロケットランチャー','重自走砲','軽自走砲','対空ミサイル','Artillery','SupplyTruck','Rockets','HeavySpGun','LightSpGun')
