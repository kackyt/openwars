"""branch_foot_plan.py の分岐ログ（on、OPENWARS_FERRY_DROP_DIAG=1）の FERRY-BLOCK（降ろさなかった手番）と FERRY-REPLAN（行き先の選び直し）を集計する。
全輸送車・分岐本番（BRANCH start 以降）だけ。同じ手番・同じ輸送車の重複は最後の 1 行。"""
import re, glob, sys, collections
sys.path.insert(0, 'scripts/artillery_destination')
from hexlib import dist
block = {}; replan = {}
TAG = sys.argv[1] if len(sys.argv) > 1 else 'on'  # 版の名前（branch_foot_plan.py の TAG）
for log in sorted(glob.glob(f'.tmp/art20/{TAG}_s*/g*/seed0.log')):
    run = log.split('/')[2] + '/' + log.split('/')[3]
    t = None
    for l in open(log, encoding='utf8', errors='replace'):
        if l.startswith('BRANCH start'):
            t = int(l.split()[-1]); continue
        if t is None: continue
        m = re.match(r'BRANCH round (\d+) done', l)
        if m: t = int(m[1]) + 1; continue
        m = re.match(r'FERRY-BLOCK id=(\d+) gun_at=\((\d+), (\d+)\) plan=\((\d+), (\d+)\) final=(\w+) cf_no_own=(\w+) near=(.*)', l)
        if m:
            block[(run, t, m[1])] = (m, l); continue
        m = re.match(r'FERRY-REPLAN id=(\d+) gun_at=\((\d+), (\d+)\) prev=\((\d+), (\d+)\) why=(\S+) new=\((\d+), (\d+)\) foot=(\w+) turns=(\d+) heavy=(\d+)', l)
        if m:
            replan[(run, t, m[1])] = m
print(f'降ろさなかった判断（FERRY-BLOCK）: {len(block)} 件（全輸送車・手番ごと）')
cf = sum(1 for (m, _) in block.values() if m[7] == 'true')
print(f'  味方が居なければ降ろせた（cf_no_own）: {cf} 件 ({cf/len(block):.0%})')
cat = collections.Counter(); occ_types = collections.Counter(); stop_types = collections.Counter()
for (m, l) in block.values():
    cells = re.findall(r'\((\d+), (\d+)\):(\w+)\{([^}]*)\}<([^>]*)>', m[8])
    ok_cells = [c for c in cells if c[2] == 'ok']
    for c in cells:
        if c[3].startswith('own'):
            occ_types[c[3]] += 1
        for st in c[4].split(','):
            if st.startswith('[own'): stop_types[st.strip('[]')] += 1
    if ok_cells:
        # 降ろせるマスはあるが、隣に止まれない
        sts = ','.join(c[4] for c in ok_cells).split(',')
        if any(s.startswith('[own') for s in sts): k = '降ろせるマスはあるが、隣の止まるマスを味方がふさぐ'
        elif any(s == 'unsafe' for s in sts): k = '降ろせるマスはあるが、隣の止まるマスが危険'
        else: k = '降ろせるマスはあるが、隣の止まるマスへ今手番に届かない'
    else:
        rs = collections.Counter(c[2] if not (c[2] == 'occupied' and c[3].startswith('own')) else 'occupied_own' for c in cells)
        k = '近くのマスが全部だめ: ' + '・'.join(f'{r}' for r, _ in rs.most_common(2))
    cat[k] += 1
print('  分類:')
for k, v in cat.most_common(): print(f'    {v:4d}  {k}')
print('  行き先と隣のマスに立つ味方（延べ）:', dict(occ_types.most_common(12)))
print('  降ろすマスの隣の止まるマスをふさぐ味方（延べ）:', dict(stop_types.most_common(12)))
print()
print(f'行き先の選び直し（FERRY-REPLAN）: {len(replan)} 件')
why = collections.Counter(m[6] for m in replan.values())
print('  前の行き先を捨てた理由:', dict(why.most_common()))
far = [(k, m) for k, m in replan.items() if dist((int(m[4]), int(m[5])), (int(m[7]), int(m[8]))) >= 6]
print(f'  6 マス以上離れた所へ移った（方面の入れ替わり）: {len(far)} 件')
print('    理由:', dict(collections.Counter(m[6] for _, m in far).most_common()))
for (run, t, cid), m in sorted(far)[:25]:
    print(f'    {run} R{t} 輸送車{cid[-3:]} at=({m[2]},{m[3]}) prev=({m[4]},{m[5]}) why={m[6]} -> new=({m[7]},{m[8]}) foot={m[9]} turns={m[10]} heavy={m[11]}')
print()
print('== 降ろさなかった判断を、行き先までの距離と手番の終わりの判断かで分ける')
c2 = collections.Counter(); cfc = collections.Counter()
for (m, l) in block.values():
    d = dist((int(m[2]), int(m[3])), (int(m[4]), int(m[5])))
    near = '行き先まで2マス以内' if d <= 2 else ('3〜6マス' if d <= 6 else '7マス以上')
    key = (near, 'final' if m[6] == 'true' else '先に判断')
    c2[key] += 1
    if m[7] == 'true': cfc[key] += 1
for k, v in sorted(c2.items()):
    print(f'  {k[0]:12s} {k[1]:6s}: {v:4d} 件、うち味方が居なければ降ろせた {cfc[k]}')
# 行き先まで2マス以内で降ろせなかったときの、ふさいでいた味方の内訳
occ2 = collections.Counter()
for (m, l) in block.values():
    d = dist((int(m[2]), int(m[3])), (int(m[4]), int(m[5])))
    if d > 2 or m[7] != 'true': continue
    for c in re.findall(r'\((\d+), (\d+)\):(\w+)\{([^}]*)\}<([^>]*)>', m[8]):
        if c[3].startswith('own'): occ2[c[3]] += 1
        for st in c[4].split(','):
            if st.startswith('[own'): occ2['止まるマス ' + st.strip('[]')] += 1
print('  2マス以内・味方が居なければ降ろせた手番の、ふさいでいた味方（延べ）:', dict(occ2.most_common(12)))
