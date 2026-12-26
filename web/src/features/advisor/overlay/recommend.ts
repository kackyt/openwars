/**
 * @file recommend.ts
 * @description おすすめの手と、ほかの候補をマップに示す印。
 */
import { sameCell, sameMove } from "../moves";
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
      const cargo = board.units.find(({ id }) => id === move.cargo);
      return {
        ...EMPTY_OVERLAY,
        litUnits: [move.cargo],
        boxes: [{ cell: move.drop_to, tone: "own", strong: true }],
        arrows: [{ from: to, to: move.drop_to, tone: "own", head: true }],
        ghosts: cargo
          ? [
              {
                sprite: { unitType: cargo.type, faction: cargo.faction },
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

/** 手の番号を出すマス。部隊の手は今いるマス、生産は施設 */
const origin = (move: ProposedMove, board: BoardView): Cell | null => {
  if (move.kind === "end_turn") return null;
  return move.kind === "produce" ? move.site : unitCell(board, move.unit);
};

/**
 * 選んだ手 `shown` を大きく、ほかの候補を点線と番号で示します。
 * `shown` を省くと、1 番目の候補を選んだものとします。
 */
export const recommendOverlay = (
  candidates: Candidate[],
  shown: { move: ProposedMove; facts: MoveFacts | null } | null,
  board: BoardView,
): OverlayModel => {
  const main = shown ?? candidates[0];
  if (!main) return EMPTY_OVERLAY;

  const numbers: { cell: Cell; ranks: number[]; main: boolean }[] = [];
  let overlay = moveOverlay(main.move, main.facts, board);
  for (const { move, rank } of candidates) {
    const from = origin(move, board);
    if (!from) continue;
    const isMain = sameMove(move, main.move);
    const same = numbers.find(({ cell }) => sameCell(cell, from));
    if (same) {
      same.ranks.push(rank);
      same.main ||= isMain;
    } else {
      numbers.push({ cell: from, ranks: [rank], main: isMain });
    }
    if (isMain) continue;
    const moves = "unit" in move && !sameCell(from, move.to);
    overlay = mergeOverlays(overlay, {
      ...EMPTY_OVERLAY,
      litUnits: "unit" in move ? [move.unit] : [],
      arrows: moves ? [{ from, to: move.to, tone: "muted", dotted: true }] : [],
    });
  }

  return {
    ...overlay,
    dim: DIM,
    badges: [
      ...overlay.badges,
      ...numbers.map(({ cell, ranks, main: isMain }) => ({
        cell,
        text: ranks.join("・"),
        shape: "circle" as const,
        tone: isMain ? ("plain" as const) : ("muted" as const),
      })),
    ],
  };
};
