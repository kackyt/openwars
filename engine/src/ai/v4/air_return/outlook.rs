//! 1機の、停止先ごとの帰投の可否。行き先を選ぶ側（輸送の判断など）が候補を絞るのに使う。
use super::*;
use std::collections::BTreeMap;

/// 未行動の1機について、今手番に移動できるセルと、そこから帰投できるかを答える。
pub(crate) struct ReturnOutlook<'a> {
    board: ReturnBoard<'a>,
    now: Flight,
    /// 今手番に移動できるセル → (移動コスト, 燃料)
    moves: BTreeMap<Cell, (u32, u32)>,
}

impl<'a> ReturnOutlook<'a> {
    pub(crate) fn observe(board: &'a PlayerBoard, id: Entity) -> Option<Self> {
        let board = ReturnBoard::new(board, id)?;
        let now = shadow::current(&board)?;
        let moves = board.moves(now.pos, now.fuel);
        Some(Self { board, now, moves })
    }

    /// 今すぐ帰る場合の、着陸する空港と着陸までの手番数。帰れない・空母へ降りる場合は `None`。
    pub(crate) fn landing(&self) -> Option<(Cell, u32)> {
        let arrival = estimate(&self.board, self.now).ok()?;
        arrival
            .carrier
            .is_none()
            .then_some((arrival.pos, arrival.turns))
    }

    /// `stop` へ移動し、隣の `dropped` へ積荷を降ろした後も帰投できるか。
    ///
    /// 味方の占有だけが理由で降りられない場合は、退去で解決し得るので帰投できる側に数える。
    pub(crate) fn returns_after_drop(&self, stop: Cell, dropped: Cell) -> bool {
        let Some((_, cost)) = self.moves.get(&stop) else {
            return false;
        };
        let after = Flight {
            pos: stop,
            fuel: self.now.fuel - cost,
            spent: true,
            ..self.now
        };
        let result = if self.board.sites.iter().any(|(site, _)| *site == dropped) {
            // 降ろした部隊が空港を塞ぐ。
            let mut board = self.board.clone();
            board.sites.retain(|(site, _)| *site != dropped);
            board.blocked = true;
            estimate(&board, after)
        } else {
            estimate(&self.board, after)
        };
        matches!(result, Ok(_) | Err(Failure::Occupied))
    }
}
