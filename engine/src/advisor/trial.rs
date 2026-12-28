//! 使い捨ての盤面。控えの盤面と V4 の計画を写し、先へ進めて結果だけを読む。
//!
//! 写し元は `&World` で受け取るので、控えの盤面と、その後の V4 の手は変わらない。

use bevy_ecs::archetype::Archetype;
use bevy_ecs::prelude::*;
use serde::Serialize;

use super::moves::ProposedMove;
use crate::ai::plan_copy::{copy_ai_state, copy_resources};
use crate::ai::runtime::turn::execute_production_step;
use crate::collections::HashSet;
use crate::components::{
    ActionCompleted, Ammo, CargoCapacity, Faction, Fuel, GridPosition, HasMoved, Health, PlayerId,
    Property, Transporting, UnitId, UnitStats,
};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{
    CombatLedger, DamageChart, GameRng, LandingLog, Map, MatchState, Players, ProductionDiagnostic,
    Terrain, UnitRegistry,
};
use crate::session::command::{
    GameCommand, discard_pending_commands, pending_commands, send_commands,
};
use crate::session::run_pending;
use crate::systems::movement::reachable_tiles_for;

/// 1 手番に V4 を進める回数の上限（終わらないときの保険）。
const MAX_STEPS: usize = 256;

/// 購入の見込みの確かさ。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PurchaseBasis {
    /// 部隊は動き終わっている。V4 がこの手番に実際に選ぶ購入
    Final,
    /// まだ動かす部隊がある。施設の上の部隊がどくものとした見込み
    Estimate,
}

/// 使い捨ての盤面とそのスケジュール。
pub(super) struct TrialBoard {
    world: World,
    schedule: Schedule,
}

impl TrialBoard {
    /// `board` の部隊・拠点と、V4 の計画をすべて写す。送られたままの命令とイベントは写さない。
    pub(super) fn copy_of(board: &World) -> Self {
        let (mut world, schedule) = crate::setup::create_world();
        copy_resources!(board, world;
            CombatLedger,
            DamageChart,
            LandingLog,
            Map,
            MasterDataRegistry,
            MatchState,
            Players,
            ProductionDiagnostic,
            UnitRegistry,
        );
        // 対局の乱数の種は写さない。先へ進めても、実際のダメージは分からない
        world.insert_resource(GameRng::new(0));
        copy_ai_state(board, &mut world);
        copy_entities(board, &mut world);
        Self { world, schedule }
    }

    pub(super) fn world(&self) -> &World {
        &self.world
    }

    /// 規則の検索には `&mut World` が要る。使い捨ての盤面なので、対局も控えの盤面も変わらない。
    pub(super) fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    /// この手番にこれから買う部隊を、買う順に求める。`next` は V4 の今の提案。
    ///
    /// 提案が生産か手番の終了なら、部隊は動き終わっているので、V4 が実際に選ぶ購入と一致する。
    /// まだ動かす部隊があれば、施設の上の部隊がどくものとした見込みになる。
    pub(super) fn purchases(
        &mut self,
        player: PlayerId,
        next: &ProposedMove,
    ) -> (PurchaseBasis, Vec<ProposedMove>) {
        match next {
            ProposedMove::EndTurn => (PurchaseBasis::Final, Vec::new()),
            // 提案した購入は、もう V4 の購入の列から出ている
            ProposedMove::Produce { .. } => {
                self.run(&next.to_commands(player));
                let mut purchases = vec![next.clone()];
                // V4 は、買った部隊も入れて分隊を見直してから次を選ぶことがある。生産の段だけで
                // なく、手番をそのまま進める
                purchases.extend(self.buy_until_done(player, crate::ai::execute_ai_turn));
                (PurchaseBasis::Final, purchases)
            }
            _ => {
                self.vacate_production_sites(player);
                // 手番をそのまま進めると部隊が動いてしまうので、生産の段だけを進める
                (
                    PurchaseBasis::Estimate,
                    self.buy_until_done(player, execute_production_step),
                )
            }
        }
    }

    /// 命令を実行する。
    fn run(&mut self, commands: &[GameCommand]) {
        send_commands(&mut self.world, commands);
        run_pending(&mut self.world, &mut self.schedule);
    }

    /// 自軍の生産施設の上にいる、まだ動いていない自軍部隊を、近くの空いたマスへどかす。
    ///
    /// V4 が生産を決めるのは部隊をすべて動かした後で、施設の上に残った部隊があると、その施設では
    /// 買わない。手番の途中の盤面のまま求めると、これから動く部隊の分だけ購入が抜け落ちる。
    fn vacate_production_sites(&mut self, player: PlayerId) {
        let world = &mut self.world;
        let master = world.resource::<MasterDataRegistry>().clone();
        let sites: HashSet<GridPosition> = world
            .query::<(&GridPosition, &Property)>()
            .iter(world)
            .filter(|(_, property)| {
                property.owner_id == Some(player)
                    && master.is_production_facility(property.terrain.as_str())
            })
            .map(|(at, _)| *at)
            .collect();
        let mut taken: HashSet<GridPosition> = HashSet::default();
        let mut blockers = Vec::new();
        for (entity, at, faction, moved, done) in world
            .query_filtered::<(
                Entity,
                &GridPosition,
                &Faction,
                &HasMoved,
                &ActionCompleted,
            ), Without<Transporting>>()
            .iter(world)
        {
            taken.insert(*at);
            if faction.0 == player && sites.contains(at) && !moved.0 && !done.0 {
                blockers.push((*at, entity));
            }
        }
        blockers.sort_unstable_by_key(|(at, _)| (at.y, at.x));
        for (from, entity) in blockers {
            let tiles = reachable_tiles_for(world, entity);
            let map = world.resource::<Map>();
            let nearest = tiles
                .into_iter()
                .map(|(x, y)| GridPosition { x, y })
                .filter(|at| !taken.contains(at) && !sites.contains(at))
                .min_by_key(|at| (map.distance(from.x, from.y, at.x, at.y), at.y, at.x));
            if let Some(to) = nearest
                && let Some(mut at) = world.get_mut::<GridPosition>(entity)
            {
                *at = to;
                taken.remove(&from);
                taken.insert(to);
            }
        }
    }

    /// 買うものがなくなるまで `step` で V4 を 1 手ずつ進め、買った順に返す。`step` は、出した
    /// 命令の内容か、手番を終えたら None を返す。
    fn buy_until_done(
        &mut self,
        player: PlayerId,
        step: fn(&mut World, PlayerId) -> Option<String>,
    ) -> Vec<ProposedMove> {
        let mut bought = Vec::new();
        for _ in 0..MAX_STEPS {
            if step(&mut self.world, player).is_none() {
                // 買うものがなくなると手番終了の命令が出る。盤面は進めない
                discard_pending_commands(&mut self.world);
                break;
            }
            let commands = pending_commands(&self.world);
            let before = self.funds(player);
            run_pending(&mut self.world, &mut self.schedule);
            // 盤面が受け付けなかった購入は資金が減らないので、数えない
            if self.funds(player) != before
                && let Some(mv @ ProposedMove::Produce { .. }) =
                    ProposedMove::from_commands(&commands)
            {
                bought.push(mv);
            }
        }
        bought
    }

    /// 残りの資金。
    pub(super) fn funds(&self, player: PlayerId) -> u32 {
        let players = &self.world.resource::<Players>().0;
        players
            .iter()
            .find(|p| p.id == player)
            .map_or(0, |p| p.funds)
    }
}

/// 部隊が必ず持つ部品。
type UnitCore = (
    UnitId,
    Faction,
    GridPosition,
    Health,
    UnitStats,
    HasMoved,
    ActionCompleted,
);

/// `$bundle` に、中身のある `$part` を足して、1 度にまとめて付ける。
macro_rules! insert_together {
    ($entity:expr, $bundle:expr;) => {
        $entity.insert($bundle)
    };
    ($entity:expr, $bundle:expr; $part:expr $(, $rest:expr)*) => {
        match $part {
            Some(part) => insert_together!($entity, ($bundle, part); $($rest),*),
            None => insert_together!($entity, $bundle; $($rest),*),
        }
    };
}

/// 部隊と拠点を写す。
///
/// V4 の生産には、部隊を調べる順番で結果が変わる所がある。その順番は、部品の組（archetype）が
/// 作られた順で決まるので、元の盤面と同じ組を同じ順に作る。部品を 1 つずつ付けると、途中の組が
/// 余分に作られて順番がずれるので、1 度にまとめて付ける。
fn copy_entities(from: &World, to: &mut World) {
    // V4 の計画は部隊を Entity の番号で覚えているので、同じ番号で作る
    let entities: Vec<_> = from.iter_entities().map(|e| (e.id(), ())).collect();
    let Some(&(first, ())) = entities.first() else {
        return;
    };
    to.insert_or_spawn_batch(entities)
        .expect("作ったばかりの盤面なので、どの番号も空いている");
    // 今は当てはまる部隊がいない組も、順番を保つために作る
    for archetype in from.archetypes().iter() {
        make_archetype(from, archetype, &mut to.entity_mut(first));
    }
    for source in from.iter_entities() {
        let mut copy = to.entity_mut(source.id());
        if let Some(core) = unit_core(&source) {
            insert_together!(copy, core;
                source.get::<Fuel>().copied(),
                source.get::<Ammo>().copied(),
                source.get::<CargoCapacity>().cloned(),
                source.get::<Transporting>().copied()
            );
        } else if let (Some(at), Some(property)) =
            (source.get::<GridPosition>(), source.get::<Property>())
        {
            copy.insert((*at, *property));
        }
    }
}

fn unit_core(unit: &EntityRef) -> Option<UnitCore> {
    Some((
        *unit.get()?,
        *unit.get()?,
        *unit.get()?,
        *unit.get()?,
        unit.get::<UnitStats>()?.clone(),
        *unit.get()?,
        *unit.get()?,
    ))
}

/// `archetype` と同じ部品の組を、`blank` に中身のない部品を付けて作る。`blank` は空に戻す。
fn make_archetype(from: &World, archetype: &Archetype, blank: &mut EntityWorldMut) {
    fn has<T: Component>(world: &World, archetype: &Archetype) -> bool {
        world
            .component_id::<T>()
            .is_some_and(|id| archetype.contains(id))
    }
    let at = GridPosition { x: 0, y: 0 };
    if has::<UnitStats>(from, archetype) {
        let core: UnitCore = (
            UnitId(uuid::Uuid::nil()),
            Faction(PlayerId(0)),
            at,
            Health { current: 0, max: 0 },
            UnitStats::default(),
            HasMoved(false),
            ActionCompleted(false),
        );
        let fuel = has::<Fuel>(from, archetype).then_some(Fuel { current: 0, max: 0 });
        let ammo = has::<Ammo>(from, archetype).then_some(Ammo {
            ammo1: 0,
            max_ammo1: 0,
            ammo2: 0,
            max_ammo2: 0,
        });
        let cargo = has::<CargoCapacity>(from, archetype).then(|| CargoCapacity {
            max: 0,
            loaded: Vec::new(),
        });
        let carried = has::<Transporting>(from, archetype).then_some(Transporting(blank.id()));
        insert_together!(blank, core; fuel, ammo, cargo, carried);
    } else if has::<Property>(from, archetype) {
        blank.insert((at, Property::new(Terrain::Plains, None, 0)));
    }
    blank.clear();
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::advisor::moves::Cell;
    use crate::advisor::proposal::Planner;
    use crate::ai::ai_version::{AiVersion, PlayerAiSettings};
    use crate::resources::{GridTopology, UnitType};
    use crate::session::{GameSession, active_player};

    const P1: PlayerId = PlayerId(1);
    const P2: PlayerId = PlayerId(2);

    /// 複製検証の通常テストで回すターン上限（P1 側 V4 の主要リソースが出そろう手番）。
    const COPY_CHECK_TURNS: u32 = 4;
    /// 複製検証で使う代表マップ。
    const COPY_CHECK_MAPS: [&str; 6] = ["map_1", "map_3", "map_5", "map_6", "map_29", "map_37"];
    /// 通常の購入一致テストの対象（代表構造と、分隊見直しの回帰ケース map_56）。
    const PURCHASE_CHECK_CASES: [(&str, AiVersion, u32, usize); 4] = [
        ("map_1", AiVersion::V1, 3, 2),
        ("map_6", AiVersion::V1, 3, 2),
        ("map_3", AiVersion::V1, 3, 2),
        ("map_56", AiVersion::V4, 5, 3),
    ];
    /// 網羅検証（`--ignored`）で回す全代表マップ。
    const ALL_PURCHASE_CHECK_MAPS: [&str; 7] = [
        "map_1", "map_3", "map_5", "map_6", "map_29", "map_37", "map_56",
    ];
    const FULL_PURCHASE_CHECK_TURNS: u32 = 5;
    const FULL_PURCHASE_MIN_COMPARED: usize = 3;

    /// P1 を V4、P2 を指定した AI 版で打つ対局。
    fn v4_game_vs(map: &str, p2: AiVersion) -> GameSession {
        let master = MasterDataRegistry::load().unwrap();
        let mut game = GameSession::new(&master, map, GridTopology::Hex, Some(1)).unwrap();
        let mut settings = PlayerAiSettings::default();
        settings.set_version(P1, AiVersion::V4);
        settings.set_version(P2, p2);
        game.world_mut().insert_resource(settings);
        game
    }

    fn turn(world: &World) -> u32 {
        world.resource::<MatchState>().current_turn_number.0
    }

    /// 盤面にある Resource の名前。イベントと、写さないと決めたものは除く。
    fn resources(world: &World) -> BTreeSet<String> {
        world
            .storages()
            .resources
            .iter()
            .filter(|(_, data)| data.is_present())
            .filter_map(|(id, _)| Some(world.components().get_name(id)?.to_owned()))
            .filter(|name| {
                !["Events<", "::Schedules", "::WaitProbe"]
                    .iter()
                    .any(|skipped| name.contains(skipped))
            })
            .collect()
    }

    /// 部隊と拠点を調べる順番。
    fn orders(world: &mut World) -> [Vec<Entity>; 3] {
        [
            world
                .query_filtered::<Entity, With<UnitStats>>()
                .iter(world)
                .collect(),
            world
                .query::<(Entity, &GridPosition, &Faction)>()
                .iter(world)
                .map(|(entity, ..)| entity)
                .collect(),
            world
                .query_filtered::<Entity, With<Property>>()
                .iter(world)
                .collect(),
        ]
    }

    /// 部隊と拠点の状態。
    fn board(world: &World) -> BTreeSet<String> {
        world
            .iter_entities()
            .map(|e| {
                format!(
                    "{} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
                    e.id(),
                    e.get::<GridPosition>(),
                    e.get::<Property>(),
                    e.get::<Faction>(),
                    e.get::<UnitStats>(),
                    e.get::<Health>(),
                    e.get::<Fuel>(),
                    e.get::<Ammo>(),
                    e.get::<CargoCapacity>(),
                    e.get::<Transporting>(),
                    e.get::<HasMoved>(),
                    e.get::<ActionCompleted>(),
                    e.get::<UnitId>(),
                )
            })
            .collect()
    }

    /// 写し忘れた Resource や部品があると、見込みが V4 の判断とずれる。
    #[test]
    fn everything_v4_knows_is_copied() {
        std::thread::scope(|scope| {
            for map in COPY_CHECK_MAPS {
                scope.spawn(move || {
                    let mut game = v4_game_vs(map, AiVersion::V4);
                    let mut prev_turn = 0;
                    let mut prev_resources = BTreeSet::new();
                    // リソース集合が変わった手かターン切り替わり時だけ全複製してコストを抑える
                    while turn(game.world()) < COPY_CHECK_TURNS {
                        game.step_ai();
                        let current_turn = turn(game.world());
                        let current_resources = resources(game.world());
                        if current_turn != prev_turn || current_resources != prev_resources {
                            let mut copy = TrialBoard::copy_of(game.world());
                            assert_eq!(resources(copy.world()), current_resources, "{map}");
                            // V4 が部隊と拠点を調べる順番も同じ
                            assert_eq!(orders(&mut copy.world), orders(game.world_mut()), "{map}");
                            prev_turn = current_turn;
                            prev_resources = current_resources;
                        }
                    }
                    let copy = TrialBoard::copy_of(game.world());
                    assert_eq!(board(copy.world()), board(game.world()), "{map}");
                    // セーブから復元した盤面では、部品が付く順が違う
                    let save = crate::serialize::export_save_data(game.world_mut(), map).unwrap();
                    let master = game.world().resource::<MasterDataRegistry>().clone();
                    let mut game = GameSession::from_save(&save, &master).unwrap();
                    let mut copy = TrialBoard::copy_of(game.world());
                    assert_eq!(orders(&mut copy.world), orders(game.world_mut()), "{map}");
                });
            }
        });
    }

    fn assert_purchases_match(map: &str, p2: AiVersion, max_turns: u32, min_compared: usize) {
        let mut game = v4_game_vs(map, p2);
        let mut compared = 0;
        while turn(game.world()) <= max_turns {
            if active_player(game.world()) != Some(P1) {
                game.step_ai();
                continue;
            }
            let first = propose(&mut game);
            if !matches!(first, ProposedMove::Produce { .. }) {
                game.submit(&first.to_commands(P1));
                continue;
            }
            let mut trial = TrialBoard::copy_of(game.advisor_mut().1.board());
            let (basis, expected) = trial.purchases(P1, &first);
            assert_eq!(basis, PurchaseBasis::Final);
            let mut bought = Vec::new();
            loop {
                let mv = propose(&mut game);
                game.submit(&mv.to_commands(P1));
                if mv == ProposedMove::EndTurn {
                    break;
                }
                bought.push(mv);
            }
            assert_eq!(expected, bought, "{map} {} ターン目", turn(game.world()));
            compared += 1;
        }
        assert!(
            compared >= min_compared,
            "{map}: 比べた手番が {compared} しかない"
        );
    }

    /// 部隊が動き終わった盤面では、見込みが、その手番に V4 が実際に買う部隊と順序まで一致する。
    ///
    /// map_56 の 5 ターン目は、1 件買った後に V4 が分隊を見直し、次に買う部隊が変わる。
    #[test]
    fn purchases_match_what_v4_buys_after_the_last_move() {
        std::thread::scope(|scope| {
            for (map, p2, max_turns, min_compared) in PURCHASE_CHECK_CASES {
                scope.spawn(move || assert_purchases_match(map, p2, max_turns, min_compared));
            }
        });
    }

    /// 7 マップ × 5 ターンの V4 同士で、購入見込みと実購入の一致を網羅確認する。
    #[test]
    #[ignore = "7 マップの網羅検証（重いので release で実行する）"]
    fn purchases_match_what_v4_buys_across_all_representative_maps() {
        std::thread::scope(|scope| {
            for map in ALL_PURCHASE_CHECK_MAPS {
                scope.spawn(move || {
                    assert_purchases_match(
                        map,
                        AiVersion::V4,
                        FULL_PURCHASE_CHECK_TURNS,
                        FULL_PURCHASE_MIN_COMPARED,
                    );
                });
            }
        });
    }

    fn propose(game: &mut GameSession) -> ProposedMove {
        let (real, advisor) = game.advisor_mut();
        advisor.propose(real).unwrap().mv.clone()
    }

    /// 首都の隣に工場が 1 つだけある盤面で、工場の上の部隊を `put` で置いたときの購入の施設。
    fn sites_with(put: impl FnOnce(&mut World, GridPosition)) -> Vec<Cell> {
        let master = MasterDataRegistry::load().unwrap();
        let (mut world, _) =
            crate::setup::initialize_world_from_master_data(&master, "map_1").unwrap();
        let mut settings = PlayerAiSettings::default();
        settings.set_version(P1, AiVersion::V4);
        world.insert_resource(settings);
        // 工場を 1 つだけ残す
        let mut factories: Vec<_> = world
            .query::<(Entity, &GridPosition, &Property)>()
            .iter(&world)
            .filter(|(_, _, property)| {
                property.owner_id == Some(P1) && property.terrain == Terrain::Factory
            })
            .map(|(entity, at, _)| (at.y, at.x, entity))
            .collect();
        factories.sort_unstable();
        let (y, x, _) = factories.remove(0);
        for (.., entity) in factories {
            world.despawn(entity);
        }
        put(&mut world, GridPosition { x, y });
        // 計画を立ててから写す
        let mut planner = Planner::default();
        let next = planner.propose(&mut world).unwrap().mv.clone();
        TrialBoard::copy_of(&world)
            .purchases(P1, &next)
            .1
            .into_iter()
            .filter_map(|mv| match mv {
                ProposedMove::Produce { site, .. } if site == (GridPosition { x, y }).into() => {
                    Some(site)
                }
                _ => None,
            })
            .collect()
    }

    fn infantry(world: &mut World, player: PlayerId, at: GridPosition, done: bool) {
        let stats = world
            .resource::<UnitRegistry>()
            .get_stats(UnitType::Infantry)
            .unwrap()
            .clone();
        world.spawn((
            UnitId(uuid::Uuid::new_v4()),
            at,
            Faction(player),
            Health {
                current: 100,
                max: 100,
            },
            Fuel {
                current: stats.max_fuel,
                max: stats.max_fuel,
            },
            Ammo {
                ammo1: stats.max_ammo1,
                max_ammo1: stats.max_ammo1,
                ammo2: stats.max_ammo2,
                max_ammo2: stats.max_ammo2,
            },
            HasMoved(done),
            ActionCompleted(done),
            stats,
        ));
    }

    #[test]
    fn units_that_can_still_move_make_room_on_factories() {
        assert_eq!(sites_with(|_, _| ()).len(), 1);
        assert_eq!(
            sites_with(|world, at| infantry(world, P1, at, false)).len(),
            1
        );
    }

    #[test]
    fn blocked_factories_are_not_offered() {
        assert_eq!(
            sites_with(|world, at| infantry(world, P1, at, true)),
            vec![]
        );
        assert_eq!(
            sites_with(|world, at| infantry(world, P2, at, false)),
            vec![]
        );
    }
}
