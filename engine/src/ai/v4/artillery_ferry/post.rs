//! 砲台の受け持ち（据わってよい範囲と、向かう先）。
//!
//! 運搬のすべての段階（運ぶ砲台を選ぶ・降ろす所を選ぶ・その場で撃つ・補給役を付ける・迎えに行く・
//! 行き先が無いときに進む先）が、この 1 つの定義で「砲台がどこに居るべきか」を判断する。
//! 段階ごとに別の物差しを使うと、ある段階で降ろした砲台を別の段階が「範囲の外」と見て運び去る。
//!
//! - 従来（既定）: 攻めの進軍路の要衝（`update_gun_routes`）か、守り場所（`guard_posts`）。
//! - 前衛の足元の運搬（`foot_plan`）: 前線。降ろし先を前衛の位置で決めるので、受け持ちも前衛で決める。
//!   - 範囲: 前衛から射程以内で、近くの前衛より敵の首都に近くないマス（前衛の盾の後ろを射程まで広げたもの）。
//!   - 向かう先: 積んでいれば輸送車の行き先、据わっていれば砲台の入れる最寄りの前衛のマス。
//!   - 前線ができる前（方面の帯に前衛が居ない）: 砲台を運ぶ輸送車から見た迎え撃つ要衝（`sector_site`。
//!     方面の帯の中の `intercept_site`、無ければ方面の起点）から射程＋余裕以内。
//!   - 守り: 据わった所から進軍路の配分案の守りの要衝を射程に収める砲台は、その要衝を守る
//!     （範囲は要衝から射程以内。前線へ運ばない）。
//!   - 前衛は方面の帯（最初に選んだ迎え撃つ要衝から敵の首都への道）に居る部隊だけ（`vanguard`）。

use super::{ArtilleryFerry, Cell, is_artillery_carrier, route_zone_radius};
use crate::ai::context::board::BoardUnit;
use crate::components::GridPosition;

/// 受け持ちの種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PostKind {
    /// 攻めの進軍路の要衝（従来）。
    Route,
    /// 守り場所（従来）。
    Guard,
    /// 前線（前衛の足元の運搬）。
    Front,
    /// 前線ができる前の、迎え撃つ要衝（前衛の足元の運搬）。
    Intercept,
}

/// 砲台の受け持ち。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct GunPost {
    pub kind: PostKind,
    /// 向かう先（要衝・守り場所・前衛のマス・迎え撃つ要衝）。
    pub point: GridPosition,
}

impl GunPost {
    /// 前へ進む受け持ちか（守り場所だけは、寄ってくる敵を待つ）。
    pub(super) fn advancing(&self) -> bool {
        self.kind != PostKind::Guard
    }

    /// 撃てる敵が居なくても、向かう先から離れていれば前へ運び直す受け持ちか。
    /// 前線は範囲そのものが前衛について動くので、範囲の中に居れば運び直さない。
    pub(super) fn presses_to_point(&self) -> bool {
        matches!(self.kind, PostKind::Route | PostKind::Intercept)
    }

    /// 診断用の名前。
    pub(super) fn label(&self) -> &'static str {
        match self.kind {
            PostKind::Route => "route",
            PostKind::Guard => "guard",
            PostKind::Front => "front",
            PostKind::Intercept => "intercept",
        }
    }
}

fn at(cell: Cell) -> GridPosition {
    GridPosition {
        x: cell.0,
        y: cell.1,
    }
}

impl ArtilleryFerry<'_> {
    /// 砲台の受け持ち。無ければ None（従来は配分案の無い砲台、前衛の足元の運搬では敵が居ないとき）。
    pub(super) fn post(&self, gun: &BoardUnit) -> Option<GunPost> {
        if !self.foot_plan {
            return self
                .routes
                .get(&gun.entity)
                .map(|point| GunPost {
                    kind: PostKind::Route,
                    point: *point,
                })
                .or_else(|| {
                    self.guards.get(&gun.entity).map(|point| GunPost {
                        kind: PostKind::Guard,
                        point: *point,
                    })
                });
        }
        if let Some(point) = self.defense_point(gun) {
            return Some(GunPost {
                kind: PostKind::Guard,
                point,
            });
        }
        if !self.front_cells().is_empty() {
            return self.front_anchor(gun).map(|cell| GunPost {
                kind: PostKind::Front,
                point: at(cell),
            });
        }
        self.pre_front_site(gun).map(|cell| GunPost {
            kind: PostKind::Intercept,
            point: at(cell),
        })
    }

    /// そのマスが、砲台の受け持ちの範囲か。
    pub(super) fn in_zone(&self, gun: &BoardUnit, cell: Cell) -> bool {
        if !self.foot_plan {
            // 攻めの砲台は要衝から射程＋余裕まで、守りの砲台は守り場所を射程に収めるマスまで
            // （敵を追って前へ出ない）。配分案が無ければどこでもよい。
            if let Some(point) = self.routes.get(&gun.entity) {
                return self.distance(cell, *point) <= route_zone_radius(&gun.stats);
            }
            return self
                .guards
                .get(&gun.entity)
                .is_none_or(|point| self.distance(cell, *point) <= gun.stats.max_range);
        }
        if let Some(point) = self.defense_point(gun) {
            return self.distance(cell, point) <= gun.stats.max_range;
        }
        if !self.front_cells().is_empty() {
            return self.behind_front_within(cell, gun.stats.max_range);
        }
        self.pre_front_site(gun)
            .is_none_or(|site| self.distance(cell, at(site)) <= route_zone_radius(&gun.stats))
    }

    /// 守りの砲台の受け持ち（前衛の足元の運搬）: 据わった所から進軍路の配分案の守りの要衝を
    /// 射程に収めている砲台は、その要衝を守る（前線へ運ばない）。人間ログ（map_20 の P2）は、
    /// 自軍首都の隣の工場 (21,15)・(20,15) で作った砲台 2 基を、東の守りとしてその場に据えたまま
    /// 撃たせた（守りの要衝 (24,13) まで 5・6 マス）。西へ運んだ 5 基は (19,19) で作った（11 マス）。
    fn defense_point(&self, gun: &BoardUnit) -> Option<GridPosition> {
        if !self.defense_guns || !gun.is_deployed() {
            return None;
        }
        self.defend_points
            .iter()
            .filter(|point| self.distance(Self::cell(gun.position), **point) <= gun.stats.max_range)
            .min_by_key(|point| {
                (
                    self.distance(Self::cell(gun.position), **point),
                    point.y,
                    point.x,
                )
            })
            .copied()
    }

    /// 前衛のマス（手番の判断ごとに 1 回だけ求める）。
    fn front_cells(&self) -> &[Cell] {
        self.front.get_or_init(|| {
            self.vanguard()
                .iter()
                .map(|unit| Self::cell(unit.position))
                .collect()
        })
    }

    /// 前衛から `reach` マス以内で、近くの前衛より敵の首都に近くないマスか。
    fn behind_front_within(&self, cell: Cell, reach: u32) -> bool {
        let front = self.front_cells();
        if !front
            .iter()
            .any(|unit| self.distance(cell, at(*unit)) <= reach)
        {
            return false;
        }
        let nearest_front = front
            .iter()
            .filter(|unit| self.distance(cell, at(**unit)) <= reach + 1)
            .map(|unit| self.to_capital(*unit))
            .min()
            .unwrap_or(u32::MAX);
        self.to_capital(cell) >= nearest_front
    }

    /// 前線の受け持ちの向かう先: 積んでいれば輸送車の行き先、無ければ砲台の入れる最寄りの前衛のマス。
    fn front_anchor(&self, gun: &BoardUnit) -> Option<Cell> {
        let carrier = self
            .cargo_of
            .iter()
            .find(|(_, cargo)| **cargo == gun.entity)
            .map(|(carrier, _)| *carrier);
        if let Some(plan) =
            carrier.and_then(|carrier| self.foot_plans.borrow().get(&carrier).copied())
        {
            return Some(plan);
        }
        let origin = carrier
            .and_then(|carrier| self.unit(carrier))
            .map_or(gun.position, |carrier| carrier.position);
        self.front_cells().iter().copied().min_by_key(|cell| {
            (
                !self.passable(&gun.stats, *cell),
                self.distance(*cell, origin),
                *cell,
            )
        })
    }

    /// 前線ができる前の受け持ち: 迎え撃つ要衝。運搬の行き先（`deliver_to_intercept`）と同じく、
    /// 砲台を運ぶ輸送車から求める（積んでいればその輸送車、据わっていれば最寄りの輸送車）。
    /// 輸送車ごとに、判断ごとに 1 回だけ求める。
    fn pre_front_site(&self, gun: &BoardUnit) -> Option<Cell> {
        let carrier = self
            .cargo_of
            .iter()
            .find(|(_, cargo)| **cargo == gun.entity)
            .and_then(|(carrier, _)| self.unit(*carrier))
            .or_else(|| {
                self.own()
                    .filter(|unit| is_artillery_carrier(&unit.stats))
                    .min_by_key(|unit| {
                        (
                            self.distance(Self::cell(unit.position), gun.position),
                            unit.entity,
                        )
                    })
            })?;
        if let Some(site) = self.intercept.borrow().get(&carrier.entity) {
            return *site;
        }
        let site = self.sector_site(carrier, gun);
        self.intercept.borrow_mut().insert(carrier.entity, site);
        site
    }
}
