//! 前線の編成で、資金より先に決める「要るもの」。
//!
//! 資金の端数で前衛や砲台の購入が入れ替わらないよう、盤面だけから次を決める。
//! - 前衛の必要数: 進軍路の幅 + 1（最低 3）。ユーザーの目安。
//! - 砲台を買うか: 置き場所が残っているか、据えてから 4 手番で価格を回収できるか、守りが足りているか。
//!
//! 資金は呼び出し側（`allocate_front_force`）が、実行の時期と端数の軽歩兵にだけ使う。

use super::*;
use crate::ai::v4::capital_route::force_demand::frontage_width;

/// 前衛の必要数の下限。広い盤面でも、狭い通路でも 3 両は前に置く（ユーザーの目安）。
const MIN_SCREENS: u32 = 3;

/// 前衛の必要数: 進軍路の幅 + 1。ただし最低 3。
pub(super) fn screen_target(width: u32) -> u32 {
    width.saturating_add(1).max(MIN_SCREENS)
}

/// 主戦場の地点の前面で、敵と同時に接する通路の幅。
///
/// 既存の `frontage_width`（守りの地点の前面で、敵が同時に戦闘へ加われるマスの数）を、
/// 主戦場の地点に当てて使う。進入の可否は占領部隊の 1 手番の到達で測る。
pub(super) fn route_width(
    map: &Map,
    master_data: &MasterDataRegistry,
    capture_unit: &UnitStats,
    anchor: GridPosition,
    enemies: &[UnitSnapshot],
    player: PlayerId,
    cache: &mut ActionTurnDistanceCache,
) -> u32 {
    let mut turns = |from: GridPosition, to: GridPosition| {
        property_control::capture_arrival_turns(
            map,
            master_data,
            (from.x, from.y),
            (to.x, to.y),
            capture_unit.movement_type,
            capture_unit.max_movement,
            capture_unit.max_fuel,
            player,
            cache,
        )
    };
    frontage_width(map, anchor, enemies, &mut turns)
}
