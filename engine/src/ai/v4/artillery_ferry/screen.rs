//! 生産した砲台の集結点から実際の降車予定地へ、前衛を先行させる。
use super::*;
use crate::ai::v4::plan_revision::V4RollingPlanRegistry;
use crate::ai::v4::rolling_plan::is_non_combat_transport;
use crate::components::EntityId;
use foot_plan::FRONT_SCREEN_DISTANCE;

/// 砲台の購入時には集結点を使い、輸送が決まったら輸送計画を正本にする。
/// 前衛は個体を固定せず、到着済みの味方で近接する複数の砲座を守ってよい。
#[derive(Debug, Default, Clone)]
pub(in crate::ai::v4) struct GunTeams {
    pub(in crate::ai::v4) execute_turn: u32,
    pub(in crate::ai::v4) staging: Option<GridPosition>,
    pub(in crate::ai::v4) missing: Option<GridPosition>,
    /// 生産命令の時点ではまだ部隊IDがないため、翌手番だけ生産施設・兵種・派遣先で照合する。
    pub(in crate::ai::v4) reinforcement: Option<(GridPosition, UnitType, GridPosition)>,
    pub(super) handled: HashSet<Cell>,
    pub(super) done: bool,
}

/// 盤面の再構成は派遣が終わるまで。生産時に次の手番の計画と入れ替える。
pub(crate) fn decide_screen(
    world: &mut World,
    player: PlayerId,
    skip: &HashSet<Entity>,
) -> Option<(Entity, AiCommand)> {
    let registry = world.get_resource::<V4RollingPlanRegistry>()?;
    let team = registry.gun_teams.get(&player)?;
    let turn = world
        .get_resource::<crate::resources::MatchState>()?
        .current_turn_number
        .0;
    // 同じ手番の生産キュー消化中には新しい計画を実行しない。
    if team.done || team.execute_turn != turn {
        return None;
    }
    let reserved = reserved_gun_sites(world, player);
    world.resource_scope(|world, mut registry: Mut<V4RollingPlanRegistry>| {
        let plan = registry.gun_teams.get_mut(&player)?;
        let decision = with_ferry(world, player, skip, false, |ferry| {
            ferry.reserved_sites.replace(reserved);
            ferry.screen_order(plan)
        });
        plan.done = decision.is_none();
        decision
    })
}

fn direct(unit: &BoardUnit) -> bool {
    unit.stats.min_range <= 1 && !is_non_combat_transport(&unit.stats)
}

impl ArtilleryFerry<'_> {
    /// 指名購入の派遣先を最優先し、降車済みの砲座・輸送中の行き先・集結点の順に見る。
    fn screen_sites(&self, plan: &GunTeams) -> Vec<GridPosition> {
        let mut sites = Vec::new();
        if let Some((_, _, site)) = plan.reinforcement {
            sites.push(site);
        }
        for gun in self.own().filter(|u| is_ferried_gun(&u.stats)) {
            if !self.on_own_facility(Self::cell(gun.position)) && self.enemy_near(gun) {
                sites.push(gun.position);
            }
        }
        for carrier in self.own().filter(|u| self.carries_ferried_gun(u)) {
            if let Some(gun) = self.unit(self.cargo_of[&carrier.entity])
                && let Some(post) = self.post(gun)
            {
                sites.push(post.point);
            }
        }
        sites.extend(plan.staging);
        sites
    }

    /// 砲台の前に立てる安全なマスを優先し、届かなければ地形に沿って接近する。
    fn screen_destination(
        &self,
        unit: &BoardUnit,
        site: GridPosition,
        ahead: impl Fn(Cell) -> bool,
    ) -> Option<Cell> {
        let cell = Self::cell(site);
        let stops = self.stops(unit);
        let safe = |p: Cell| {
            p != cell
                && !self.reserved_sites.borrow().contains(&p)
                && !self.on_own_facility(p)
                && self.threat.damage_hp(unit, p) < unit.health.unwrap_or(100)
        };
        stops
            .iter()
            .copied()
            .filter(|&p| ahead(p) && safe(p))
            .min_by_key(|&p| (self.threat.damage_hp(unit, p), self.distance(p, site), p))
            .or_else(|| {
                let costs = self.travel_costs(unit, cell);
                let here = *costs.get(&Self::cell(unit.position))?;
                stops
                    .iter()
                    .copied()
                    .filter(|&p| costs.get(&p).is_some_and(|&cost| cost < here) && safe(p))
                    .min_by_key(|p| (costs[p], self.threat.damage_hp(unit, *p), *p))
            })
    }

    /// 1地点につき1件だけ派遣し、同じ砲座を複数の輸送車が目指しても重複させない。
    pub(super) fn screen_order(&self, plan: &mut GunTeams) -> Option<(Entity, AiCommand)> {
        for site in self.screen_sites(plan) {
            let cell = Self::cell(site);
            if !plan.handled.insert(cell) {
                continue;
            }
            let Some(enemy) = self
                .enemies()
                .filter(|e| direct(e))
                .min_by_key(|e| (self.distance(cell, e.position), Self::cell(e.position)))
            else {
                continue;
            };
            let gap = self.distance(cell, enemy.position);
            let ahead = |p: Cell| {
                p != cell
                    && self.distance(p, site) <= FRONT_SCREEN_DISTANCE
                    && self.distance(p, enemy.position) < gap
            };
            // 同じ方面に前衛が進出中なら、遠い仮の集結点に向けて別方面から引き抜かない。
            if plan.staging == Some(site)
                && plan.reinforcement.is_none()
                && self.own().any(|u| {
                    direct(u)
                        && self.distance(Self::cell(u.position), site) <= u.stats.max_movement
                        && self.distance(Self::cell(u.position), enemy.position) < gap
                })
                && !self
                    .own()
                    .any(|u| direct(u) && ahead(Self::cell(u.position)))
            {
                continue;
            }
            // 到着を待つ最後の一人だけは突出させない。複数いれば通常戦術に任せる。
            let mut present = self
                .own()
                .filter(|u| direct(u) && ahead(Self::cell(u.position)));
            if let Some(guard) = present.next() {
                if present.next().is_none()
                    && self.can_act(guard)
                    && plan.staging == Some(site)
                    && !self.on_unowned_property(Self::cell(guard.position))
                    && !self
                        .reserved_sites
                        .borrow()
                        .contains(&Self::cell(guard.position))
                    && self.threat.damage_hp(guard, Self::cell(guard.position))
                        < guard.health.unwrap_or(100)
                    && self.best_shot(guard, Self::cell(guard.position)).is_none()
                {
                    return Some((
                        guard.entity,
                        AiCommand::Wait {
                            target_pos: guard.position,
                        },
                    ));
                }
                continue;
            }
            let mut candidates: Vec<_> = self
                .own()
                .filter(|u| {
                    direct(u)
                        && self.can_act(u)
                        && !self.moved.contains(&u.entity)
                        && !self.on_unowned_property(Self::cell(u.position))
                        && !self.committed_resupply.contains_key(&u.entity)
                })
                .collect();
            candidates.sort_by_key(|u| {
                let requested = plan.reinforcement == Some((u.position, u.stats.unit_type, site));
                let distance = self.distance(cell, u.position);
                (
                    !requested,
                    distance
                        .saturating_sub(FRONT_SCREEN_DISTANCE)
                        .div_ceil(u.stats.max_movement.max(1)),
                    u.stats.cost,
                    distance,
                    Self::cell(u.position),
                )
            });
            for unit in candidates {
                let start = Self::cell(unit.position);
                if let Some(p) = self.screen_destination(unit, site, ahead) {
                    if super::drop_diagnostics_enabled() {
                        eprintln!(
                            "GUN-SCREEN site={cell:?} escort={} from={start:?} to={p:?}",
                            unit.entity.id_bits()
                        );
                    }
                    return Some((
                        unit.entity,
                        AiCommand::Wait {
                            target_pos: GridPosition { x: p.0, y: p.1 },
                        },
                    ));
                }
            }
            plan.missing.get_or_insert(site);
        }
        None
    }
}
