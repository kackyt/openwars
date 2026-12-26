/**
 * @file refs.ts
 * @description 会話の返答が触れた部隊、拠点、手を、今の欄の表示に重ねる印。
 */
import type { Ref } from "../llm/reply";
import type { NamedMove } from "../llm/tools";
import { type BoardView, EMPTY_OVERLAY, mergeOverlays, type OverlayModel, unitCell } from "./model";
import { moveOverlay } from "./recommend";

const refOverlay = (ref: Ref, moves: Record<string, NamedMove>, board: BoardView): OverlayModel => {
  const nothing: OverlayModel = { ...EMPTY_OVERLAY, litUnits: [] };
  switch (ref.kind) {
    case "unit": {
      const cell = unitCell(board, ref.id);
      if (!cell) return nothing;
      return { ...nothing, litUnits: [ref.id], boxes: [{ cell, tone: "plain", strong: true }] };
    }
    case "base":
      // V4 の計画にない拠点にも触れるので、取る拠点の金や、守る拠点の水色は使わない
      return { ...nothing, boxes: [{ cell: ref.at, tone: "plain", strong: true }] };
    case "move": {
      const known = moves[ref.id];
      return known ? moveOverlay(known.move, null, board) : nothing;
    }
  }
};

export const refsOverlay = (
  refs: Ref[],
  moves: Record<string, NamedMove>,
  board: BoardView,
): OverlayModel =>
  refs
    .map((ref) => refOverlay(ref, moves, board))
    .reduce(mergeOverlays, { ...EMPTY_OVERLAY, litUnits: [] });
