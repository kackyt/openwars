//! 部隊と拠点の `Entity` を表す、並べ替えのできる 64 ビットの ID。
//!
//! `bevy_ecs` の `Entity::to_bits()` と `Entity` の大小比較は、番号を反転した内部表現を使うので、
//! 番号の若い（先に作られた）部隊ほど大きな値になる。AI は同点の候補から番号の若い部隊を選ぶため、
//! そのまま使うと手が変わる。並べ替え、同点の比較、JSON や画面との受け渡しには、必ずここの ID を使う。
//! `to_bits()` と `Entity` の大小比較は使わない。

use bevy_ecs::entity::{EntityGeneration, EntityIndex};
use bevy_ecs::prelude::Entity;
use std::collections::{BTreeMap, btree_map};

/// `Entity` と ID の相互変換。
pub trait EntityId: Sized {
    /// 上位 32 ビットが世代（1 から）、下位 32 ビットが番号の ID。小さいほど先に作られた部隊になる。
    ///
    /// 計画の名前は ID を文字列にして並べるので、桁数がそろうように世代を 1 から数える。
    fn id_bits(self) -> u64;

    /// [`EntityId::id_bits`] の逆変換。Entity を表せない値なら None。
    fn from_id_bits(bits: u64) -> Option<Self>;
}

impl EntityId for Entity {
    fn id_bits(self) -> u64 {
        ((u64::from(self.generation().to_bits()) + 1) << 32) | u64::from(self.index_u32())
    }

    fn from_id_bits(bits: u64) -> Option<Self> {
        let index = EntityIndex::from_raw_u32(bits as u32)?;
        let generation = EntityGeneration::from_bits(((bits >> 32) as u32).checked_sub(1)?);
        Some(Entity::from_index_and_generation(index, generation))
    }
}

/// 番号だけから Entity を作る。まだ盤面にない部隊の仮の ID に使う。
///
/// # Panics
/// `index` が `u32::MAX` のとき。この番号は `bevy_ecs` が予約している。
pub fn entity_from_index(index: u32) -> Entity {
    Entity::from_raw_u32(index).expect("Entity の番号に u32::MAX は使えない")
}

/// 重複のない Entity の集まり。必ず ID の順（先に作られた部隊から）に取り出せる。
///
/// `BTreeSet<Entity>` は `Entity` の大小比較で並び、番号の新しい部隊が先に来るので使わない。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntitySet(BTreeMap<u64, Entity>);

impl EntitySet {
    pub fn new() -> Self {
        Self::default()
    }

    /// 加える。まだ含まれていなかったときは true。
    pub fn insert(&mut self, entity: Entity) -> bool {
        self.0.insert(entity.id_bits(), entity).is_none()
    }

    /// 外す。含まれていたときは true。
    pub fn remove(&mut self, entity: &Entity) -> bool {
        self.0.remove(&entity.id_bits()).is_some()
    }

    pub fn contains(&self, entity: &Entity) -> bool {
        self.0.contains_key(&entity.id_bits())
    }

    /// 条件に合うものだけを残す。
    pub fn retain(&mut self, mut keep: impl FnMut(&Entity) -> bool) {
        self.0.retain(|_, entity| keep(entity));
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> btree_map::Values<'_, u64, Entity> {
        self.0.values()
    }
}

impl Extend<Entity> for EntitySet {
    fn extend<I: IntoIterator<Item = Entity>>(&mut self, entities: I) {
        self.0.extend(
            entities
                .into_iter()
                .map(|entity| (entity.id_bits(), entity)),
        );
    }
}

impl FromIterator<Entity> for EntitySet {
    fn from_iter<I: IntoIterator<Item = Entity>>(entities: I) -> Self {
        let mut set = Self::new();
        set.extend(entities);
        set
    }
}

impl<const N: usize> From<[Entity; N]> for EntitySet {
    fn from(entities: [Entity; N]) -> Self {
        entities.into_iter().collect()
    }
}

impl IntoIterator for EntitySet {
    type Item = Entity;
    type IntoIter = btree_map::IntoValues<u64, Entity>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_values()
    }
}

impl<'a> IntoIterator for &'a EntitySet {
    type Item = &'a Entity;
    type IntoIter = btree_map::Values<'a, u64, Entity>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_ecs::prelude::World;

    #[test]
    fn earlier_entities_come_first() {
        let mut order = [30, 10, 20].map(entity_from_index);
        order.sort_by_key(|entity| entity.id_bits());
        assert_eq!(order, [10, 20, 30].map(entity_from_index));
    }

    /// 番号を使い回した部隊は、番号が若くても、最初の世代の部隊より後になる。
    #[test]
    fn reused_index_comes_after_the_first_generation() {
        let mut world = World::new();
        let first = world.spawn_empty().id();
        let second = world.spawn_empty().id();
        let freed = world.despawn_no_free(first).unwrap();
        let reused = world.spawn_empty_at(freed).unwrap().id();
        assert_eq!(reused.index(), first.index());
        assert!(first.id_bits() < second.id_bits());
        assert!(second.id_bits() < reused.id_bits());
        assert_eq!(Entity::from_id_bits(reused.id_bits()), Some(reused));
    }

    #[test]
    fn entity_set_is_unique_and_ordered_by_id() {
        let mut set = EntitySet::from([30, 10, 20, 10].map(entity_from_index));
        assert_eq!(set.len(), 3);
        assert!(!set.insert(entity_from_index(20)));
        assert!(set.remove(&entity_from_index(10)));
        assert!(!set.contains(&entity_from_index(10)));
        let order: Vec<_> = set.into_iter().collect();
        assert_eq!(order, [20, 30].map(entity_from_index));
    }

    /// 文字列にしても、番号の順に並ぶ。
    #[test]
    fn ids_keep_their_order_as_text() {
        let [ninth, tenth] = [9, 10].map(|index| entity_from_index(index).id_bits().to_string());
        assert!(ninth < tenth);
    }

    #[test]
    fn broken_id_is_rejected() {
        // 世代がない
        assert_eq!(Entity::from_id_bits(5), None);
        // 使えない番号
        assert_eq!(Entity::from_id_bits((1 << 32) | u64::from(u32::MAX)), None);
    }
}
