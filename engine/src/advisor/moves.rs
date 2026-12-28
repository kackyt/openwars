//! 助言で扱う「手」の型、対局への命令との変換、合法性の判定。
//!
//! 合法性は対局側の各 system が使う問い合わせ関数に任せ、ルールをここで書き直さない。

use bevy_ecs::prelude::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::ai::command::AiCommand;
use crate::components::{
    ActionCompleted, CargoCapacity, Damagable, Faction, GridPosition, HasMoved, Health, PlayerId,
    Property, Transporting, UnitStats,
};
use crate::events::{
    AttackUnitCommand, CapturePropertyCommand, LoadUnitCommand, MergeUnitCommand, MoveUnitCommand,
    ProduceUnitCommand, SupplyUnitCommand, UnloadUnitCommand, WaitUnitCommand,
};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{Map, Players, UnitRegistry, UnitType};
use crate::session::active_player;
use crate::session::command::GameCommand;
use crate::systems::{action, combat, merge, movement, production, supply, transport};

/// 部隊の ID。JSON では 10 進の文字列にする。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct UnitKey(pub Entity);

impl Serialize for UnitKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0.to_bits())
    }
}

impl<'de> Deserialize<'de> for UnitKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        // 外から来た値なので、panic する `Entity::from_bits` は使わない
        text.parse()
            .ok()
            .and_then(|bits| Entity::try_from_bits(bits).ok())
            .map(Self)
            .ok_or_else(|| D::Error::custom(format!("部隊の ID が不正です: {text}")))
    }
}

/// 兵種。JSON では盤面の部隊一覧（`get_units`）と同じ小文字の名前にする。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct UnitTypeKey(pub UnitType);

impl Serialize for UnitTypeKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format!("{:?}", self.0).to_lowercase())
    }
}

impl<'de> Deserialize<'de> for UnitTypeKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        UnitType::from_english_str(&text)
            .map(Self)
            .ok_or_else(|| D::Error::custom(format!("知らない兵種です: {text}")))
    }
}

/// マップ上のマス。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct Cell {
    pub x: usize,
    pub y: usize,
}

impl Cell {
    pub(super) fn position(self) -> GridPosition {
        GridPosition {
            x: self.x,
            y: self.y,
        }
    }
}

/// 1 手。部隊の手は「`to` へ移動して行動する」で 1 つ。移動しないときは `to` が現在地。
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProposedMove {
    Wait {
        unit: UnitKey,
        to: Cell,
    },
    Attack {
        unit: UnitKey,
        to: Cell,
        target: UnitKey,
    },
    Capture {
        unit: UnitKey,
        to: Cell,
    },
    Supply {
        unit: UnitKey,
        to: Cell,
        target: UnitKey,
    },
    Merge {
        unit: UnitKey,
        to: Cell,
        target: UnitKey,
    },
    Load {
        unit: UnitKey,
        to: Cell,
        transport: UnitKey,
    },
    /// `unit` は輸送役。`drop_to` は降ろすマス
    Drop {
        unit: UnitKey,
        to: Cell,
        cargo: UnitKey,
        drop_to: Cell,
    },
    Produce {
        site: Cell,
        unit_type: UnitTypeKey,
    },
    EndTurn,
}

impl From<GridPosition> for Cell {
    fn from(position: GridPosition) -> Self {
        Self {
            x: position.x,
            y: position.y,
        }
    }
}

impl ProposedMove {
    /// 行動する部隊。生産と手番終了は None。
    pub fn actor(&self) -> Option<Entity> {
        match self {
            Self::Wait { unit, .. }
            | Self::Attack { unit, .. }
            | Self::Capture { unit, .. }
            | Self::Supply { unit, .. }
            | Self::Merge { unit, .. }
            | Self::Load { unit, .. }
            | Self::Drop { unit, .. } => Some(unit.0),
            Self::Produce { .. } | Self::EndTurn => None,
        }
    }

    /// 行動する部隊が止まるマス。生産と手番終了は None。
    pub(super) fn destination(&self) -> Option<Cell> {
        match *self {
            Self::Wait { to, .. }
            | Self::Attack { to, .. }
            | Self::Capture { to, .. }
            | Self::Supply { to, .. }
            | Self::Merge { to, .. }
            | Self::Load { to, .. }
            | Self::Drop { to, .. } => Some(to),
            Self::Produce { .. } | Self::EndTurn => None,
        }
    }

    /// 対局へ送る命令列にする。V4 の発行口（`ai::runtime::issue`）と同じく、
    /// 部隊の手は移動しない場合も `Move` を先に送る。
    pub fn to_commands(&self, player: PlayerId) -> Vec<GameCommand> {
        let with_move = |unit: UnitKey, to: Cell, action: GameCommand| {
            vec![
                GameCommand::Move(MoveUnitCommand {
                    unit_entity: unit.0,
                    target_x: to.x,
                    target_y: to.y,
                }),
                action,
            ]
        };
        match *self {
            Self::Wait { unit, to } => with_move(
                unit,
                to,
                GameCommand::Wait(WaitUnitCommand {
                    unit_entity: unit.0,
                }),
            ),
            Self::Attack { unit, to, target } => with_move(
                unit,
                to,
                GameCommand::Attack(AttackUnitCommand {
                    attacker_entity: unit.0,
                    defender_entity: target.0,
                }),
            ),
            Self::Capture { unit, to } => with_move(
                unit,
                to,
                GameCommand::Capture(CapturePropertyCommand {
                    unit_entity: unit.0,
                }),
            ),
            Self::Supply { unit, to, target } => with_move(
                unit,
                to,
                GameCommand::Supply(SupplyUnitCommand {
                    supplier_entity: unit.0,
                    target_entity: target.0,
                }),
            ),
            Self::Merge { unit, to, target } => with_move(
                unit,
                to,
                GameCommand::Merge(MergeUnitCommand {
                    source_entity: unit.0,
                    target_entity: target.0,
                }),
            ),
            Self::Load {
                unit,
                to,
                transport,
            } => with_move(
                unit,
                to,
                GameCommand::Load(LoadUnitCommand {
                    transport_entity: transport.0,
                    unit_entity: unit.0,
                }),
            ),
            Self::Drop {
                unit,
                to,
                cargo,
                drop_to,
            } => with_move(
                unit,
                to,
                GameCommand::Unload(UnloadUnitCommand {
                    transport_entity: unit.0,
                    cargo_entity: cargo.0,
                    target_x: drop_to.x,
                    target_y: drop_to.y,
                }),
            ),
            Self::Produce { site, unit_type } => {
                vec![GameCommand::Produce(ProduceUnitCommand {
                    target_x: site.x,
                    target_y: site.y,
                    unit_type: unit_type.0,
                    player_id: player,
                })]
            }
            Self::EndTurn => vec![GameCommand::NextPhase],
        }
    }

    /// 命令列を 1 手として読む。1 手の形になっていなければ None。
    pub fn from_commands(commands: &[GameCommand]) -> Option<Self> {
        match commands {
            [GameCommand::NextPhase] => Some(Self::EndTurn),
            [GameCommand::Produce(c)] => Some(Self::Produce {
                site: Cell {
                    x: c.target_x,
                    y: c.target_y,
                },
                unit_type: UnitTypeKey(c.unit_type),
            }),
            [GameCommand::Move(m), action] => {
                let unit = UnitKey(m.unit_entity);
                let to = Cell {
                    x: m.target_x,
                    y: m.target_y,
                };
                // 行動する部隊が移動した部隊と違う命令列は 1 手ではない
                let (actor, mv) = match action {
                    GameCommand::Wait(c) => (c.unit_entity, Self::Wait { unit, to }),
                    GameCommand::Attack(c) => (
                        c.attacker_entity,
                        Self::Attack {
                            unit,
                            to,
                            target: UnitKey(c.defender_entity),
                        },
                    ),
                    GameCommand::Capture(c) => (c.unit_entity, Self::Capture { unit, to }),
                    GameCommand::Supply(c) => (
                        c.supplier_entity,
                        Self::Supply {
                            unit,
                            to,
                            target: UnitKey(c.target_entity),
                        },
                    ),
                    GameCommand::Merge(c) => (
                        c.source_entity,
                        Self::Merge {
                            unit,
                            to,
                            target: UnitKey(c.target_entity),
                        },
                    ),
                    GameCommand::Load(c) => (
                        c.unit_entity,
                        Self::Load {
                            unit,
                            to,
                            transport: UnitKey(c.transport_entity),
                        },
                    ),
                    GameCommand::Unload(c) => (
                        c.transport_entity,
                        Self::Drop {
                            unit,
                            to,
                            cargo: UnitKey(c.cargo_entity),
                            drop_to: Cell {
                                x: c.target_x,
                                y: c.target_y,
                            },
                        },
                    ),
                    _ => return None,
                };
                (actor == unit.0).then_some(mv)
            }
            _ => None,
        }
    }

    /// AI が評価した命令を手として読む。
    pub(super) fn from_ai(unit: Entity, command: &AiCommand) -> Self {
        let unit = UnitKey(unit);
        match *command {
            AiCommand::Attack {
                target_pos,
                target_entity,
            } => Self::Attack {
                unit,
                to: target_pos.into(),
                target: UnitKey(target_entity),
            },
            AiCommand::Capture { target_pos } => Self::Capture {
                unit,
                to: target_pos.into(),
            },
            AiCommand::Wait { target_pos } => Self::Wait {
                unit,
                to: target_pos.into(),
            },
            AiCommand::Merge {
                target_pos,
                target_entity,
            } => Self::Merge {
                unit,
                to: target_pos.into(),
                target: UnitKey(target_entity),
            },
            AiCommand::Load {
                target_pos,
                transport_entity,
            } => Self::Load {
                unit,
                to: target_pos.into(),
                transport: UnitKey(transport_entity),
            },
            AiCommand::Drop {
                transport_target_pos,
                cargo_drop_pos,
                cargo_entity,
            } => Self::Drop {
                unit,
                to: transport_target_pos.into(),
                cargo: UnitKey(cargo_entity),
                drop_to: cargo_drop_pos.into(),
            },
            AiCommand::Supply {
                target_pos,
                target_entity,
            } => Self::Supply {
                unit,
                to: target_pos.into(),
                target: UnitKey(target_entity),
            },
        }
    }

    /// 人が読む短い表記。手を実行する前の盤面で作る。
    pub fn label(&self, world: &World) -> String {
        // 部隊の兵種名
        let name = |key: UnitKey| {
            world
                .get::<UnitStats>(key.0)
                .map_or("不明な部隊", |stats| stats.unit_type.as_str())
        };
        // 部隊の現在地。盤面にいない部隊なら、何も書かない
        let place = |key: UnitKey| {
            world
                .get::<GridPosition>(key.0)
                .map_or_else(String::new, |p| format!(" ({},{})", p.x, p.y))
        };
        // 「兵種 (現在地) → (移動先) 行動」の形
        let moving = |unit: UnitKey, to: Cell, action: String| {
            format!(
                "{}{} → ({},{}) {action}",
                name(unit),
                place(unit),
                to.x,
                to.y
            )
        };
        match *self {
            Self::Wait { unit, to } => moving(unit, to, "待機".to_owned()),
            Self::Attack { unit, to, target } => {
                // 同じ兵種の別の敵と見分けられるように、相手の位置も書く
                moving(
                    unit,
                    to,
                    format!("{}{} を攻撃", name(target), place(target)),
                )
            }
            Self::Capture { unit, to } => moving(unit, to, "占領".to_owned()),
            Self::Supply { unit, to, target } => moving(
                unit,
                to,
                format!("{}{} に補給", name(target), place(target)),
            ),
            Self::Merge { unit, to, target } => moving(unit, to, format!("{}に合流", name(target))),
            Self::Load {
                unit,
                to,
                transport,
            } => moving(unit, to, format!("{}に搭載", name(transport))),
            Self::Drop {
                unit,
                to,
                cargo,
                drop_to,
            } => moving(
                unit,
                to,
                format!("{}を({},{})に降車", name(cargo), drop_to.x, drop_to.y),
            ),
            Self::Produce { site, unit_type } => {
                format!("({},{}) で{}を生産", site.x, site.y, unit_type.0.as_str())
            }
            Self::EndTurn => "ターン終了".to_owned(),
        }
    }
}

/// 手が合法でない理由。
#[derive(Debug, thiserror::Error, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IllegalMove {
    #[error("自軍の部隊ではありません")]
    NotYourUnit,
    #[error("その部隊はいません")]
    UnknownUnit,
    #[error("行動済みです")]
    AlreadyActed,
    /// 移動先や降車先が、届かないか止まれないマス
    #[error("移動範囲の外です")]
    OutOfMoveRange,
    #[error("攻撃が届きません")]
    OutOfAttackRange,
    #[error("間接攻撃は、移動した手番には撃てません")]
    IndirectAfterMove,
    #[error("占領できる拠点ではありません")]
    NotCapturable,
    #[error("その相手には実行できません")]
    InvalidPartner,
    #[error("その施設では今は作れません")]
    FacilityUnavailable,
    #[error("その施設では作れない部隊です")]
    UnitNotProducible,
    #[error("資金が足りません")]
    InsufficientFunds,
}

/// 控えの盤面の手番の軍にとって、手が合法かを確かめる。盤面は変えない。
///
/// 決着の有無は呼び出し側が確かめる。
pub fn validate(world: &mut World, mv: &ProposedMove) -> Result<(), IllegalMove> {
    match *mv {
        ProposedMove::Wait { unit, to } => {
            let (unit, _) = check_move(world, unit, to)?;
            check_vacant(world, unit, to)
        }
        ProposedMove::Attack { unit, to, target } => {
            let (unit, moved) = check_move(world, unit, to)?;
            let target = unit_on_board(world, target)?;
            check_vacant(world, unit, to)?;
            if world.get::<Faction>(unit) == world.get::<Faction>(target) {
                return Err(IllegalMove::InvalidPartner);
            }
            let at = to.position();
            if combat::get_attackable_targets_at(world, unit, at, !moved).contains(&target) {
                Ok(())
            } else if moved
                && combat::get_attackable_targets_at(world, unit, at, true).contains(&target)
            {
                Err(IllegalMove::IndirectAfterMove)
            } else {
                Err(IllegalMove::OutOfAttackRange)
            }
        }
        ProposedMove::Capture { unit, to } => {
            let (unit, moved) = check_move(world, unit, to)?;
            check_vacant(world, unit, to)?;
            let actions = action::get_available_actions_at(world, unit, to.position(), moved);
            // 占領の命令は、傷んだ自軍拠点の修理も兼ねる
            (actions.can_capture || actions.can_repair)
                .then_some(())
                .ok_or(IllegalMove::NotCapturable)
        }
        ProposedMove::Supply { unit, to, target } => {
            let (unit, _) = check_move(world, unit, to)?;
            let target = unit_on_board(world, target)?;
            check_vacant(world, unit, to)?;
            partner_in(
                supply::get_suppliable_targets_at(world, unit, to.position()),
                target,
            )
        }
        ProposedMove::Merge { unit, to, target } => {
            let (unit, _) = check_move(world, unit, to)?;
            let target = unit_on_board(world, target)?;
            partner_in(
                merge::get_mergable_targets_at(world, unit, to.position()),
                target,
            )
        }
        ProposedMove::Load {
            unit,
            to,
            transport: carrier,
        } => {
            let (unit, _) = check_move(world, unit, to)?;
            let carrier = unit_on_board(world, carrier)?;
            partner_in(
                transport::get_loadable_transports_at(world, unit, to.position()),
                carrier,
            )
        }
        ProposedMove::Drop {
            unit,
            to,
            cargo,
            drop_to,
        } => {
            let (unit, _) = check_move(world, unit, to)?;
            check_vacant(world, unit, to)?;
            check_drop(world, unit, to, cargo, drop_to)
        }
        ProposedMove::Produce { site, unit_type } => check_produce(world, site, unit_type.0),
        ProposedMove::EndTurn => Ok(()),
    }
}

/// 盤上にいる部隊。搭載中や撃破済みの部隊は、いないものとして扱う。
fn unit_on_board(world: &World, key: UnitKey) -> Result<Entity, IllegalMove> {
    let unit = key.0;
    let on_board = world.get::<UnitStats>(unit).is_some()
        && world.get::<Faction>(unit).is_some()
        && world.get::<GridPosition>(unit).is_some()
        && world.get::<Transporting>(unit).is_none()
        && world.get::<Health>(unit).is_some_and(|h| !h.is_destroyed());
    on_board.then_some(unit).ok_or(IllegalMove::UnknownUnit)
}

/// 行動する部隊と移動先を確かめ、部隊と「この手番に移動したことになるか」を返す。
fn check_move(world: &mut World, key: UnitKey, to: Cell) -> Result<(Entity, bool), IllegalMove> {
    let unit = unit_on_board(world, key)?;
    if world.get::<Faction>(unit).map(|f| f.0) != active_player(world) {
        return Err(IllegalMove::NotYourUnit);
    }
    if world.get::<ActionCompleted>(unit).is_none_or(|a| a.0) {
        return Err(IllegalMove::AlreadyActed);
    }
    // 移動済みの部隊の移動範囲は現在地だけになる
    if !movement::reachable_tiles_for(world, unit).contains(&(to.x, to.y)) {
        return Err(IllegalMove::OutOfMoveRange);
    }
    let moved = world.get::<HasMoved>(unit).is_some_and(|h| h.0)
        || world.get::<GridPosition>(unit) != Some(&to.position());
    Ok((unit, moved))
}

/// 搭載と合流のほかは、他の部隊がいるマスには止まれない。
fn check_vacant(world: &mut World, unit: Entity, to: Cell) -> Result<(), IllegalMove> {
    let at = to.position();
    let occupied = world
        .query_filtered::<(Entity, &GridPosition), (With<Faction>, Without<Transporting>)>()
        .iter(world)
        .any(|(other, position)| other != unit && *position == at);
    (!occupied).then_some(()).ok_or(IllegalMove::OutOfMoveRange)
}

/// 対象候補に相手が含まれるかを確かめる。
fn partner_in(candidates: Vec<Entity>, partner: Entity) -> Result<(), IllegalMove> {
    candidates
        .contains(&partner)
        .then_some(())
        .ok_or(IllegalMove::InvalidPartner)
}

/// 輸送役が `to` に着いた後、`cargo` を `drop_to` に降ろせるかを確かめる。
fn check_drop(
    world: &mut World,
    carrier: Entity,
    to: Cell,
    cargo: UnitKey,
    drop_to: Cell,
) -> Result<(), IllegalMove> {
    let cargo = cargo.0;
    if world.get::<UnitStats>(cargo).is_none() {
        return Err(IllegalMove::UnknownUnit);
    }
    if !world
        .get::<CargoCapacity>(carrier)
        .is_some_and(|c| c.loaded.contains(&cargo))
    {
        return Err(IllegalMove::InvalidPartner);
    }
    // この手番に搭載した部隊は降ろせない
    if world.get::<ActionCompleted>(cargo).is_none_or(|a| a.0) {
        return Err(IllegalMove::AlreadyActed);
    }
    // 実行時は移動してから降ろすので、輸送役が空けた元のマスにも降ろせる。
    // 同じ盤面で判定するために輸送役を一時的に移し、すぐに戻す。
    let Some(origin) = world.get::<GridPosition>(carrier).copied() else {
        return Err(IllegalMove::UnknownUnit);
    };
    set_position(world, carrier, to.position());
    let tiles = transport::get_droppable_tiles_at(world, carrier, cargo, to.position());
    set_position(world, carrier, origin);
    tiles
        .contains(&(drop_to.x, drop_to.y))
        .then_some(())
        .ok_or(IllegalMove::OutOfMoveRange)
}

fn set_position(world: &mut World, unit: Entity, position: GridPosition) {
    if let Some(mut current) = world.get_mut::<GridPosition>(unit) {
        *current = position;
    }
}

/// 手番の軍が `site` で `unit_type` を生産できるかを確かめる。
fn check_produce(world: &mut World, site: Cell, unit_type: UnitType) -> Result<(), IllegalMove> {
    let unavailable = IllegalMove::FacilityUnavailable;
    // 外から来た巨大な座標は、距離の計算へ渡す前に断る
    if !world
        .get_resource::<Map>()
        .is_some_and(|map| site.x < map.width && site.y < map.height)
    {
        return Err(unavailable);
    }
    let player = active_player(world).ok_or(unavailable)?;
    if !world.contains_resource::<MasterDataRegistry>() {
        return Err(unavailable);
    }
    world.resource_scope(|world, master: Mut<MasterDataRegistry>| {
        production::can_produce_at_tile(world, player, site.x, site.y, &master)
            .map_err(|_| unavailable)?;
        let terrain = world
            .query::<(&GridPosition, &Property)>()
            .iter(world)
            .find(|(position, _)| **position == site.position())
            .map(|(_, property)| property.terrain)
            .ok_or(unavailable)?;
        if !master.can_produce_unit(terrain.as_str(), unit_type) {
            return Err(IllegalMove::UnitNotProducible);
        }
        let cost = world
            .get_resource::<UnitRegistry>()
            .and_then(|registry| registry.get_stats(unit_type))
            .map(|stats| stats.cost)
            .ok_or(IllegalMove::UnitNotProducible)?;
        let funds = world
            .get_resource::<Players>()
            .and_then(|players| players.0.iter().find(|p| p.id == player))
            .map_or(0, |p| p.funds);
        (funds >= cost)
            .then_some(())
            .ok_or(IllegalMove::InsufficientFunds)
    })
}
