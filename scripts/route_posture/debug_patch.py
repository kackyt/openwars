# 見積もりの調査で使った一時的なデバッグ出力を、作業ツリーに入れる（コミットしない）。
#   ROUTE_UNIT 行（force_demand.rs, OPENWARS_CONCENTRATE_DEBUG=1）: 各部隊をどの進軍路・予備に数えたか
#   BOARD 行（branch_sim.rs, BRANCH_BOARD_DUMP=1）: 手番の初めの盤面
# 入れたら branch_sim をビルドし直して .tmp/art20/bin/ に置き、runs.sh で
#   --env OPENWARS_CONCENTRATE_DEBUG=1 --env BRANCH_BOARD_DUMP=1 を付けて回す。
# 終わったら `git checkout engine/src/ai/v4/capital_route/force_demand.rs engine/tests/branch_sim.rs` で戻す
# （未コミットの変更がある場合は先に退避する）。
# 入れる位置は 2026-12-10 時点のコード。リポジトリ直下から実行する。
p='engine/tests/branch_sim.rs'
s=open(p).read()
old="""        for _ in 0..400 {
            // 撃破されたunitは消えるので、兵種と位置は命令の前に控えておく"""
new="""        if std::env::var_os("BRANCH_BOARD_DUMP").is_some() {
            // 一時的な調査用: 手番の初めの盤面
            let board = snapshot_json(&mut world, &md, turn);
            eprintln!("BOARD T{turn} P{} {}", active.0, board);
        }
        for _ in 0..400 {
            // 撃破されたunitは消えるので、兵種と位置は命令の前に控えておく"""
assert s.count(old)==1, p
open(p,'w').write(s.replace(old,new))
p='engine/src/ai/v4/capital_route/force_demand.rs'
s=open(p).read()
old="""    let (own_values, own_reserve) =
        partition_route_and_reserve(map, my_units, &route_fronts, own_capital);
"""
new=old+"""    if std::env::var_os("OPENWARS_CONCENTRATE_DEBUG").is_some() {
        // 一時的な調査用: 各部隊をどの進軍路（R=予備）に数えたか
        for (label, units, capital) in [("E", enemy_units, enemy_capital), ("O", my_units, own_capital)] {
            for unit in units {
                let Some(index) = route_of_unit(map, unit, &route_fronts) else {
                    continue;
                };
                let to_route = route_fronts[index]
                    .iter()
                    .map(|anchor| map.distance(unit.pos.x, unit.pos.y, anchor.x, anchor.y))
                    .min();
                let reserve = capital.zip(to_route).is_some_and(|(cap, to_route)| {
                    map.distance(unit.pos.x, unit.pos.y, cap.x, cap.y) <= to_route
                });
                eprintln!(
                    "ROUTE_UNIT {label} id={} pos={},{} value={} route={} reserve={}",
                    unit.entity.map_or(0, |e| e.to_bits()),
                    unit.pos.x,
                    unit.pos.y,
                    unit.stats.cost.saturating_mul(unit.hp) / 100,
                    index,
                    reserve
                );
            }
        }
    }
"""
assert s.count(old)==1, p
open(p,'w').write(s.replace(old,new))
print('入れました')
