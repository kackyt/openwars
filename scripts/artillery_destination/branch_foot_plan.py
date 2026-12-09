"""人間が砲台を積んだ直後の盤面から分岐させ、V4 がその砲台をどこへいつ降ろすかを人間と比べる。

使い方（リポジトリ直下から。人間ログは data/human_map20_seed0.json を .tmp/art20/logs/seed0.json に置く）:

    cargo test --release -p engine --test branch_sim --no-run   # 表示された実行ファイルを BIN に渡す
    python3 scripts/artillery_destination/branch_foot_plan.py <BIN> on 3 1   # on=OPENWARS_FERRY_FOOT_PLAN=1, off=従来
    python3 scripts/artillery_destination/branch_foot_summary.py

引数: BIN TAG(on/off) EXTRA(人間が降ろした後に進めるラウンド数) SEED [FORCED]。
FORCED に購入の一覧（branch_sim.rs の BRANCH_FORCED_PURCHASES の形）を渡すと、両軍の生産をその一覧に固定する。
環境変数 BRANCH_EXTRA_ENV に空白区切りの NAME=VALUE を入れると、分岐の実行に環境変数として渡す。
出力: .tmp/art20/<TAG>_s<SEED>/g<砲台>_f<開始>/（分岐の結果）と .tmp/art20/<TAG>_s<SEED>_summary.json。
運搬 15 回 × 1 seed で 5 分ほどかかる。
"""
import json, os, re, subprocess, sys
sys.path.insert(0, 'scripts/artillery_destination')
from hexlib import dist
BIN = sys.argv[1]
TAG = sys.argv[2]           # on / off
EXTRA = int(sys.argv[3]) if len(sys.argv) > 3 else 3
SEED = int(sys.argv[4]) if len(sys.argv) > 4 else 1
FORCED = sys.argv[5] if len(sys.argv) > 5 else None
H = {s['turn']: s for s in json.load(open('.tmp/art20/logs/seed0.json'))['results'][0]['strategic_history']}
# (砲台, 分岐開始ラウンド F, 人間が降ろしたラウンド, 人間の降ろし先)
TRIPS = [(56,3,4,(10,18)),(69,4,5,(11,18)),(76,5,15,(2,17)),(95,7,10,(6,17)),(63,10,17,(5,14)),
         (69,13,16,(4,14)),(95,20,23,(6,12)),(76,21,21,(5,13)),(69,23,24,(5,9)),(56,24,27,(8,8)),
         (63,26,26,(7,10)),(95,28,28,(8,7)),(76,28,30,(9,6)),(69,30,30,(7,7)),(63,31,33,(11,7))]
rows = []
for gun, F, dr, hdrop in TRIPS:
    out = f'.tmp/art20/{TAG}_s{SEED}/g{gun}_f{F}'
    turns = min(dr - F + 1 + EXTRA, 34 - F + 1)
    env = ['--env', 'OPENWARS_FERRY_DROP_DIAG=1']
    if TAG != 'off':  # off 以外は新しい規則（on・hold など版ごとの名前）
        env += ['--env', 'OPENWARS_FERRY_FOOT_PLAN=1']
    if FORCED:  # 両軍の生産を一覧に固定する
        env += ['--env', f'BRANCH_FORCED_PURCHASES={os.path.abspath(FORCED)}', '--env', 'BRANCH_FORCED_PLAYERS=1,2']
    # 環境変数 BRANCH_EXTRA_ENV（空白区切りの NAME=VALUE）で診断などの設定を足す
    for kv in os.environ.get('BRANCH_EXTRA_ENV', '').split():
        env += ['--env', kv]
    if not os.path.exists(f'{out}/seed0.json'):
        subprocess.run(['uv', 'run', 'python', 'scripts/run_branch_sim.py', '--logs', '.tmp/art20/logs', '--out-dir', out,
                        '--from', str(F), '--turns', str(turns), '--warmup', str(F - 1), '--map', 'map_20', '--player', '2',
                        '--jobs', '1', '--seed', str(SEED), '--bin', BIN] + env, check=True, capture_output=True)
    # 人間の盤面での輸送車
    hu = {u['unit_id']: u for u in H[F - 1]['units']}
    truck = hu[gun]['transporting_by']; tpos = (hu[truck]['x'], hu[truck]['y'])
    sh = json.load(open(f'{out}/seed0.json'))['results'][0]['strategic_history']
    start = sh[0]['units']
    import collections
    key = lambda u: (u['player_id'], u['unit_type'], (u['x'], u['y']) if not u['transporting_by'] else 'L')
    diff = collections.Counter(map(key, start)) - collections.Counter(map(key, H[F - 1]['units']))
    if diff:
        print('   開始盤面が人間と違う:', dict(diff))
    byid = {u['unit_id']: u for u in start}
    cands = [u for u in start if u['player_id'] == 2 and u['unit_type'] == '砲台' and u['transporting_by']
             and (byid[u['transporting_by']]['x'], byid[u['transporting_by']]['y']) == tpos]
    g = cands[0]['unit_id']; carrier = cands[0]['transporting_by']
    drop = None
    for s in sh[1:]:
        u = next((x for x in s['units'] if x['unit_id'] == g), None)
        if u is None:
            drop = (s['turn'], 'lost'); break
        if not u['transporting_by']:
            drop = (s['turn'], (u['x'], u['y'])); break
    # 判断の記録（この輸送車の FERRY-FOOT 行）
    log = []
    t = None
    for l in open(f'{out}/seed0.log', encoding='utf8', errors='replace'):
        if l.startswith('BRANCH start'):
            t = F; continue
        if t is None:
            continue
        m = re.match(r'BRANCH round (\d+) done', l)
        if m: t = int(m[1]) + 1; continue
        if l.startswith('FERRY-FOOT') and f'id={carrier} ' in l:
            x = f'R{t} ' + re.sub(r'FERRY-FOOT id=\d+ ', '', l.strip())
            if not log or log[-1] != x:
                log.append(x)
    kinds = {'foot': sum('-> drop' in x or '-> drop-stuck' in x for x in log), 'fallback': sum('fallback' in x for x in log)}
    rows.append((gun, F, dr, hdrop, drop, kinds))
    d = dist(drop[1], hdrop) if drop and drop[1] != 'lost' else None
    print(f'gun{gun} 積んだ後 R{F}〜  人間 R{dr} {hdrop}  V4 {drop}  距離={d}')
    for x in log[:12]:
        print('    ', x)
    if len(log) > 12:
        print('     ...', len(log) - 12, 'more')
json.dump(rows, open(f'.tmp/art20/{TAG}_s{SEED}_summary.json', 'w'))
