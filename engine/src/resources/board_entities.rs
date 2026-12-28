//! 部隊と拠点の Entity の番号を配る。
//!
//! `bevy_ecs` は Resource にも Entity の番号を使う。番号を `bevy_ecs` に任せると、AI がいつどの
//! Resource を足したかで、同じ対局でも部隊の番号が変わる。番号は AI の同点の比較に使い、助言は
//! 対局と控えの盤面で同じ番号になることを前提にしている。そこで、部隊と拠点の番号は、最初に
//! まとめて確保した分からここで配る。
//!
//! 本番の盤面で部隊と拠点を作る処理と消す処理は、必ずここを通す。

use bevy_ecs::prelude::*;
use bevy_ecs::system::SystemParam;

/// 確保しておく番号の数。盤面に同時に存在する部隊と拠点の数より十分に大きくする。
/// 使い切ったときは `bevy_ecs` に番号を任せるので、対局は続けられる。
const RESERVED: u32 = 4096;

/// 空いている番号。最後に空いた番号から使い、なければ若い番号から使う。
#[derive(Resource, Clone, Debug, Default)]
pub struct BoardEntities {
    /// 末尾から取り出す。
    free: Vec<Entity>,
    /// 確保した番号の範囲。
    first: u32,
    end: u32,
}

impl BoardEntities {
    /// 番号をまとめて確保する。ほかの Entity や Resource を足す前に、1 度だけ呼ぶ。
    pub(crate) fn reserve(world: &mut World) {
        let mut free: Vec<Entity> = world.entity_allocator().alloc_many(RESERVED).collect();
        free.sort_unstable_by_key(|entity| std::cmp::Reverse(entity.index_u32()));
        let first = free.last().map_or(0, |entity| entity.index_u32());
        let end = free.first().map_or(0, |entity| entity.index_u32() + 1);
        world.insert_resource(Self { free, first, end });
    }

    /// 確保した番号のものか。
    pub(crate) fn owns(&self, entity: Entity) -> bool {
        (self.first..self.end).contains(&entity.index_u32())
    }

    /// 空いている番号。
    pub(crate) fn free(&self) -> &[Entity] {
        &self.free
    }
}

/// 部隊か拠点を作る。
pub(crate) fn spawn_on_board<B: Bundle>(world: &mut World, bundle: B) -> EntityWorldMut<'_> {
    let reserved = world
        .get_resource_mut::<BoardEntities>()
        .and_then(|mut board| board.free.pop());
    match reserved {
        Some(entity) => world
            .spawn_at(entity, bundle)
            .expect("空いている番号だけを持っている"),
        None => world.spawn(bundle),
    }
}

/// 部隊を消す。もう消えていれば何もしない。
fn despawn_from_board(world: &mut World, entity: Entity) {
    let owned = world
        .get_resource::<BoardEntities>()
        .is_some_and(|board| board.owns(entity));
    if !owned {
        // テストが直接作った部隊
        let _ = world.try_despawn(entity);
    } else if let Ok(freed) = world.try_despawn_no_free(entity) {
        world.resource_mut::<BoardEntities>().free.push(freed);
    }
}

/// システムから部隊を作る、消す。盤面への反映は [`Commands`] と同じく後で行われる。
#[derive(SystemParam)]
pub struct BoardCommands<'w, 's> {
    commands: Commands<'w, 's>,
    board: Option<ResMut<'w, BoardEntities>>,
}

impl BoardCommands<'_, '_> {
    /// 部隊を作る。
    pub fn spawn<B: Bundle>(&mut self, bundle: B) -> Entity {
        let reserved = self.board.as_mut().and_then(|board| board.free.pop());
        let Some(entity) = reserved else {
            return self.commands.spawn(bundle).id();
        };
        self.commands.queue(move |world: &mut World| {
            world
                .spawn_at(entity, bundle)
                .expect("空いている番号だけを持っている");
        });
        entity
    }

    /// 作った部隊に部品を足す。
    pub fn insert<B: Bundle>(&mut self, entity: Entity, bundle: B) {
        self.commands.entity(entity).insert(bundle);
    }

    /// 部隊を消す。同じ部隊を 2 度消してもよい。
    pub fn despawn(&mut self, entity: Entity) {
        self.commands
            .queue(move |world: &mut World| despawn_from_board(world, entity));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{EntityId, HasMoved};

    #[derive(Resource, Default)]
    struct Unrelated;

    fn board() -> World {
        let mut world = World::new();
        BoardEntities::reserve(&mut world);
        world
    }

    /// Resource を足した時期が違っても、部隊の番号は同じ。
    #[test]
    fn resources_do_not_shift_the_numbers() {
        let mut plain = board();
        let mut busy = board();
        busy.init_resource::<Unrelated>();
        for _ in 0..3 {
            let expected = spawn_on_board(&mut plain, HasMoved(false)).id();
            assert_eq!(spawn_on_board(&mut busy, HasMoved(false)).id(), expected);
        }
    }

    /// 消した部隊の番号は次の部隊が使い、世代が進むので、ID は後から作った部隊のほうが大きい。
    #[test]
    fn a_freed_number_is_used_next() {
        let mut world = board();
        let first = spawn_on_board(&mut world, HasMoved(false)).id();
        let second = spawn_on_board(&mut world, HasMoved(false)).id();
        despawn_from_board(&mut world, first);
        despawn_from_board(&mut world, first);
        let reused = spawn_on_board(&mut world, HasMoved(false)).id();
        assert_eq!(reused.index(), first.index());
        assert!(second.id_bits() < reused.id_bits());
        let next = spawn_on_board(&mut world, HasMoved(false)).id();
        assert_eq!(next.index_u32(), second.index_u32() + 1);
    }

    /// システムからでも、直接でも、同じ番号になる。
    #[test]
    fn commands_give_the_same_numbers() {
        #[derive(Resource, Default)]
        struct Spawned(Vec<Entity>);
        let mut world = board();
        world.init_resource::<Spawned>();
        let mut schedule = Schedule::default();
        schedule.add_systems(
            |mut commands: BoardCommands, mut spawned: ResMut<Spawned>| {
                if let Some(last) = spawned.0.last() {
                    commands.despawn(*last);
                }
                spawned.0.push(commands.spawn(HasMoved(true)));
            },
        );
        for _ in 0..3 {
            schedule.run(&mut world);
        }
        let spawned = world.resource::<Spawned>().0.clone();
        assert!(world.get::<HasMoved>(spawned[2]).is_some());
        assert!(world.get_entity(spawned[1]).is_err());
        // 3 つ目は、1 つ目が消えた後の番号を使う
        assert_eq!(spawned[2].index(), spawned[0].index());
    }

    /// 番号を確保していない盤面では、`bevy_ecs` に任せる。
    #[test]
    fn works_without_reserved_numbers() {
        let mut world = World::new();
        let unit = spawn_on_board(&mut world, HasMoved(false)).id();
        despawn_from_board(&mut world, unit);
        assert!(world.get_entity(unit).is_err());
    }
}
