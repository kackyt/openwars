/**
 * @file recommend.ts
 * @description 表示中のおすすめの手をマップに示す印。
 */
import { sameCell } from "../moves";
import type { Candidate, Cell, MoveFacts, ProposedMove } from "../types";
import {
  type BoardView,
  EMPTY_OVERLAY,
  hpText,
  mergeOverlays,
  type OverlayModel,
  unitCell,
} from "./model";

const DIM = 0.42;
const FROM_FILL = 0.28;
const TO_FILL = 0.35;

/** 部隊の手のうち、移動した後にすること */
const actionOverlay = (
  move: Exclude<ProposedMove, { kind: "produce" | "end_turn" }>,
  facts: MoveFacts | null,
  board: BoardView,
): OverlayModel => {
  const { to } = move;
  /** 移動先から `partner` への矢印と、相手の枠 */
  const toward = (partner: string, tone: "danger" | "own"): OverlayModel => {
    const at = unitCell(board, partner);
    if (!at) return EMPTY_OVERLAY;
    return {
      ...EMPTY_OVERLAY,
      litUnits: [partner],
      boxes: [{ cell: at, tone, strong: true }],
      arrows: sameCell(to, at) ? [] : [{ from: to, to: at, tone, head: true }],
    };
  };

  switch (move.kind) {
    case "attack": {
      const attack = toward(move.target, "danger");
      const target = unitCell(board, move.target);
      const combat = facts?.combat;
      if (!target || !combat) return attack;
      const enemy = hpText(combat.enemy).text;
      const own = hpText(combat.own).text;
      return {
        ...attack,
        labels: [
          { cell: target, text: enemy, tone: "enemy", place: "above" },
          ...(combat.counter === "received"
            ? [{ cell: to, text: own, tone: "own", place: "below" } as const]
            : []),
        ],
      };
    }
    case "capture": {
      const capture = facts?.capture;
      return {
        ...EMPTY_OVERLAY,
        litUnits: [],
        boxes: [{ cell: to, tone: "gold", strong: true, fill: TO_FILL }],
        labels: capture
          ? [
              {
                cell: to,
                text: `耐久 ${capture.points_before} → ${capture.points_after}`,
                tone: "gold",
                place: "above",
              },
            ]
          : [],
      };
    }
    case "supply":
    case "merge":
      return toward(move.target, "own");
    case "load":
      return toward(move.transport, "own");
    case "drop": {
      // 積み荷は盤面の一覧にいないので、運んでいる部隊から探す
      const carrier = board.units.find(({ id }) => id === move.unit);
      const cargo = carrier?.cargo?.find(({ id }) => id === move.cargo);
      return {
        ...EMPTY_OVERLAY,
        litUnits: [],
        boxes: [{ cell: move.drop_to, tone: "own", strong: true }],
        arrows: [{ from: to, to: move.drop_to, tone: "own", head: true }],
        ghosts:
          carrier && cargo
            ? [
                {
                  sprite: { unitType: cargo.type, faction: carrier.faction },
                  cell: move.drop_to,
                },
              ]
            : [],
      };
    }
    case "wait":
      return { ...EMPTY_OVERLAY, litUnits: [] };
  }
};

/** 1 つの手。事実がなければ、動きだけを示します。 */
export const moveOverlay = (
  move: ProposedMove,
  facts: MoveFacts | null,
  board: BoardView,
): OverlayModel => {
  if (move.kind === "end_turn") return EMPTY_OVERLAY;
  if (move.kind === "produce") {
    return {
      ...EMPTY_OVERLAY,
      litUnits: [],
      boxes: [{ cell: move.site, tone: "own", strong: true }],
      ghosts: [
        {
          sprite: { unitType: move.unit_type, faction: board.faction },
          cell: move.site,
          bubble: true,
        },
      ],
    };
  }

  const unit = board.units.find(({ id }) => id === move.unit);
  if (!unit) return EMPTY_OVERLAY;
  const from: Cell = { x: unit.x, y: unit.y };
  const stays = sameCell(from, move.to);
  const movement: OverlayModel = {
    ...EMPTY_OVERLAY,
    litUnits: [move.unit],
    boxes: stays
      ? [{ cell: from, tone: "plain", strong: true }]
      : [
          { cell: from, tone: "plain", fill: FROM_FILL },
          { cell: move.to, tone: "plain", fill: TO_FILL, strong: true },
        ],
    arrows: stays ? [] : [{ from, to: move.to, tone: "plain", head: true }],
    ghosts: stays
      ? []
      : [{ sprite: { unitType: unit.type, faction: unit.faction }, cell: move.to }],
  };
  return mergeOverlays(movement, actionOverlay(move, facts, board));
};

/** 選んだ手だけを描きます。未選択なら先頭のおすすめを描きます。 */
export const recommendOverlay = (
  candidates: Candidate[],
  shown: { move: ProposedMove; facts: MoveFacts | null } | null,
  board: BoardView,
): OverlayModel => {
  const main = shown ?? candidates[0];
  if (!main) return EMPTY_OVERLAY;

  return { ...moveOverlay(main.move, main.facts, board), dim: DIM };
};
