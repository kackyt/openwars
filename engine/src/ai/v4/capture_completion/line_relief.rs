//! 陣地線の交代（試験スイッチ `OPENWARS_V4_LINE_RELIEF=1`、既定オフ）。
//!
//! 弱った保持役は次の敵手番に倒されやすく、陣地線が破られる。保持役を陣地線の別のマスにいる
//! 同じ兵種の味方へ合流させ、空いたマスへ、この手番に仕事のない元気な歩兵を入れる。
//! 人間戦の T5・T10 で人間が行った手（例: T10 に (3,7) の HP26 を (4,7) の HP39 へ合流させ、
//! (3,7) へ HP100 の歩兵を入れる）。座標・手番・調整定数は使わない。

use super::{Job, UnitView};
use crate::ai::command::AiCommand;
use crate::components::{GridPosition, Health};
use bevy_ecs::prelude::*;
use std::collections::BTreeSet;

/// 試験（`OPENWARS_V4_LINE_RELIEF=1`）: 陣地線の交代。
pub(super) fn enabled() -> bool {
    std::env::var("OPENWARS_V4_LINE_RELIEF").as_deref() == Ok("1")
}

/// 陣地線の交代の 1 手。弱った保持役を、陣地線の別のマスにいる同じ兵種の味方へ合流させ、
/// 空いたマスへ、この手番に仕事のない（割当のない）歩兵が入れるようにする。
///
/// 保持役の HP は合流先に移る（合計が上限以内の組だけ）ので、陣地線のマスにいる自軍の HP の合計は、
/// 空いたマスに入る歩兵の HP の分だけ増える。弱った部隊は次の敵手番に倒されやすく、陣地線が破られる。
/// 合流先は合流で行動済みになる（その手番は攻撃できない）。空いたマスの攻撃は入る歩兵が受け持つ。
///
/// 選ぶ順: HP の低い保持役から。合流先は行動済みの部隊を先に、次に HP の高い部隊。入る歩兵は HP の高い順。
/// 入る歩兵がそのマスへ実際に入るのは、次の手の割当（空いた陣地線のマス）で決まる。
pub(super) fn decide(
    world: &World,
    all: &[UnitView],
    capturers: &[&UnitView],
    reaches: &[BTreeSet<(usize, usize)>],
    pairs: &[(usize, usize)],
    jobs: &[Job],
    line_cells: &[GridPosition],
) -> Option<(Entity, AiCommand)> {
    let on_line = |position: GridPosition| line_cells.contains(&position);
    let ties = super::meaningful_ties();
    let is_holder = |i: usize| {
        pairs.iter().any(|&(pi, j)| {
            pi == i
                && matches!(jobs[j], Job::UrgentLine(_) | Job::Line(_))
                && capturers[i].position == jobs[j].position()
        })
    };
    // 仕事のない歩兵（割当で何も受け持たない）
    let mut idle = (0..capturers.len())
        .filter(|i| !pairs.iter().any(|&(pi, _)| pi == *i))
        .collect::<Vec<_>>();
    idle.sort_by_key(|&i| {
        (
            std::cmp::Reverse(capturers[i].hp),
            capturers[i].tie_rank(ties),
        )
    });
    let mut holders = (0..capturers.len())
        .filter(|&i| is_holder(i))
        .collect::<Vec<_>>();
    holders.sort_by_key(|&i| (capturers[i].hp, capturers[i].tie_rank(ties)));
    for h in holders {
        let holder = capturers[h];
        let cell = (holder.position.x, holder.position.y);
        // 空いたマスへ入れて、保持役より HP の高い歩兵
        if !idle
            .iter()
            .any(|&f| capturers[f].hp > holder.hp && reaches[f].contains(&cell))
        {
            continue;
        }
        // 試験（`OPENWARS_V4_HOLDER_SURVIVAL=1`）: 今の HP では次の敵手番に倒される保持役は、行動を終えた
        // 合流先へなら、上限を超える分を捨てる合流も行う（倒されればその HP はすべて失われる）
        let doomed = super::holder_survival()
            && !super::safe_advance::survives(world, holder.owner, holder.entity, holder.position);
        // 合流先: 陣地線の別のマスにいる同じ兵種の味方（保持役か行動済み）で、HP の合計が上限以内
        let receiver = all
            .iter()
            .filter(|unit| {
                unit.owner == holder.owner
                    && unit.entity != holder.entity
                    && unit.stats.unit_type == holder.stats.unit_type
                    && unit.stats.max_cargo == 0
                    && on_line(unit.position)
                    && (!unit.available
                        || capturers
                            .iter()
                            .position(|c| c.entity == unit.entity)
                            .is_some_and(is_holder))
                    && (unit.hp + holder.hp
                        <= world
                            .get::<Health>(unit.entity)
                            .map_or(0, |health| health.max)
                        // 上限を超える合流は、合流先がもう行動を終えているときだけ（合流先の行動を
                        // 失わない。撃破の済んだ手番の後半にだけ起きる）
                        || (doomed && !unit.available))
                    && reaches[h].contains(&(unit.position.x, unit.position.y))
            })
            .max_by_key(|unit| {
                (
                    !unit.available,
                    unit.hp,
                    std::cmp::Reverse(unit.tie_rank(ties)),
                )
            });
        let Some(receiver) = receiver else {
            continue;
        };
        if std::env::var_os("OPENWARS_TRACE_LINE_RELIEF").is_some() {
            eprintln!(
                "TRACE_LINE_RELIEF {}",
                serde_json::json!({
                    "holder": [holder.position.x, holder.position.y],
                    "holder_hp": holder.hp,
                    "receiver": [receiver.position.x, receiver.position.y],
                    "receiver_hp": receiver.hp,
                    "receiver_acted": !receiver.available,
                })
            );
        }
        return Some((
            holder.entity,
            AiCommand::Merge {
                target_pos: receiver.position,
                target_entity: receiver.entity,
            },
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{Faction, PlayerId, UnitStats};
    use crate::resources::UnitType;
    use crate::resources::master_data::{MasterDataRegistry, UnitName};

    fn stats() -> UnitStats {
        MasterDataRegistry::load()
            .unwrap()
            .create_unit_stats(&UnitName(UnitType::Infantry.as_str().to_owned()))
            .unwrap()
    }

    fn view(world: &mut World, (x, y): (usize, usize), hp: u32, available: bool) -> UnitView {
        let entity = world
            .spawn((
                Faction(PlayerId(1)),
                Health {
                    current: hp,
                    max: 100,
                },
            ))
            .id();
        UnitView {
            entity,
            position: GridPosition { x, y },
            owner: PlayerId(1),
            stats: stats(),
            hp,
            ammo: (0, 0),
            fuel: 99,
            available,
        }
    }

    /// 保持役2体と仕事のない歩兵1体の盤面（全部隊、到達マス、割当、仕事、陣地線のマス）。
    struct Board {
        all: Vec<UnitView>,
        reaches: Vec<BTreeSet<(usize, usize)>>,
        pairs: Vec<(usize, usize)>,
        jobs: Vec<Job>,
        cells: Vec<GridPosition>,
    }

    /// (3,7) と (4,7) の保持役（HP は weak_hp / other_hp）と、(3,5) の仕事のない歩兵（fresh_hp）。
    fn board(fresh_hp: u32, weak_hp: u32, other_hp: u32) -> (World, Board) {
        let mut world = World::new();
        let weak = view(&mut world, (3, 7), weak_hp, true);
        let other = view(&mut world, (4, 7), other_hp, true);
        let fresh = view(&mut world, (3, 5), fresh_hp, true);
        let cells = vec![GridPosition { x: 3, y: 7 }, GridPosition { x: 4, y: 7 }];
        let jobs = cells
            .iter()
            .map(|&c| Job::UrgentLine(c))
            .collect::<Vec<_>>();
        let reaches = vec![
            BTreeSet::from([(3, 7), (4, 7), (3, 6)]),
            BTreeSet::from([(3, 7), (4, 7), (4, 6)]),
            BTreeSet::from([(3, 7), (3, 6), (4, 6)]),
        ];
        let board = Board {
            all: vec![weak, other, fresh],
            reaches,
            // 保持役2体が自分のマスの陣地線を受け持ち、元気な歩兵には仕事がない
            pairs: vec![(0, 0), (1, 1)],
            jobs,
            cells,
        };
        (world, board)
    }

    fn run(world: &World, board: &Board) -> Option<(Entity, AiCommand)> {
        let capturers = board.all.iter().collect::<Vec<_>>();
        decide(
            world,
            &board.all,
            &capturers,
            &board.reaches,
            &board.pairs,
            &board.jobs,
            &board.cells,
        )
    }

    /// 弱い保持役は、隣の陣地線の味方へ合流する（空いたマスへ元気な歩兵が入れる）。
    #[test]
    fn weakest_holder_merges_into_line_neighbor() {
        let (world, board) = board(100, 26, 39);
        let (actor, command) = run(&world, &board).expect("交代する");
        assert_eq!(actor, board.all[0].entity);
        match command {
            AiCommand::Merge { target_entity, .. } => {
                assert_eq!(target_entity, board.all[1].entity)
            }
            other => panic!("合流ではない: {other:?}"),
        }
    }

    /// 合流すると HP が上限を超える組は作らない（HP が失われる）。
    #[test]
    fn no_merge_beyond_max_hp() {
        let (world, board) = board(100, 60, 50);
        assert!(run(&world, &board).is_none());
    }

    /// 空いたマスへ入る歩兵が保持役より弱ければ交代しない。
    #[test]
    fn no_relief_without_stronger_infantry() {
        let (world, board) = board(20, 26, 39);
        assert!(run(&world, &board).is_none());
    }

    /// 入る歩兵がそのマスへ届かなければ交代しない。
    #[test]
    fn no_relief_when_cell_unreachable() {
        let (world, mut board) = board(100, 26, 39);
        board.reaches[2].remove(&(3, 7));
        // (4,7) の保持役 HP39 なら、(3,7) の HP26 へ合流できるが、(4,7) へも誰も入れない
        assert!(run(&world, &board).is_none());
    }
}
