/**
 * @file useOverlay.ts
 * @description 今の欄と、触れているか選んだ対象から、マップに重ねる印を求めます。
 */
import { useMemo } from "react";
import { useGameStore } from "../../../store/gameStore";
import { useBoardView } from "../hooks";
import type { NamedMove } from "../llm/tools";
import { moveKey } from "../moves";
import { useAdvisorStore } from "../store/advisorStore";
import { useChatStore } from "../store/chatStore";
import { EMPTY_OVERLAY, mergeOverlays, type OverlayModel } from "./model";
import { recommendOverlay } from "./recommend";
import { refsOverlay } from "./refs";
import { strategyOverlay } from "./strategy";
import { threatOverlay } from "./threat";

/** 返答が触れた場所に付ける印。サイドバーを閉じている間は付けない */
export const useReplyOverlay = (): OverlayModel => {
  const open = useAdvisorStore((state) => state.open);
  const replyRefs = useAdvisorStore((state) => state.replyRefs);
  const touchedRef = useAdvisorStore((state) => state.touchedRef);
  const revision = useAdvisorStore((state) => state.revision);
  const turns = useChatStore((state) => state.turns);
  const board = useBoardView();

  return useMemo(() => {
    const refs = touchedRef ? [touchedRef] : replyRefs;
    if (!open || refs.length === 0) return EMPTY_OVERLAY;
    // 前の盤面の手は、部隊の位置が変わっているので示さない
    const moves: Record<string, NamedMove> = Object.fromEntries(
      turns.flatMap((turn) =>
        Object.entries(turn.moves).filter(([, move]) => move.revision === revision),
      ),
    );
    return refsOverlay(refs, moves, board);
  }, [open, replyRefs, touchedRef, revision, turns, board]);
};

/** 今の欄の印に、返答の印を重ねたもの。 */
export const useOverlay = (): OverlayModel => {
  const base = useTabOverlay();
  const reply = useReplyOverlay();
  return useMemo(() => mergeOverlays(base, reply), [base, reply]);
};

const useTabOverlay = (): OverlayModel => {
  const open = useAdvisorStore((state) => state.open);
  const tab = useAdvisorStore((state) => state.tab);
  const target = useAdvisorStore((state) => state.hovered ?? state.pinned);
  const candidates = useAdvisorStore((state) => state.candidates.value);
  const moveFacts = useAdvisorStore((state) => state.moveFacts);
  const strategy = useAdvisorStore((state) => state.strategy.value);
  const analysis = useAdvisorStore((state) => state.analysis.value);
  const threatStyle = useAdvisorStore((state) => state.threatStyle);
  const layers = useAdvisorStore((state) => state.strategyLayers);
  // 部隊を操作している間は、移動範囲の色が見えるように暗くしない
  const operating = useGameStore((state) => state.interactionState !== "idle");
  const board = useBoardView();

  return useMemo(() => {
    if (!open) return EMPTY_OVERLAY;
    const overlay = ((): OverlayModel => {
      if (tab === "strategy") {
        return strategy ? strategyOverlay(strategy, target, layers, board) : EMPTY_OVERLAY;
      }
      if (tab === "threat") {
        return analysis ? threatOverlay(analysis, target, threatStyle, board) : EMPTY_OVERLAY;
      }
      if (!candidates) return EMPTY_OVERLAY;
      const shown =
        target?.kind === "move"
          ? { move: target.move, facts: moveFacts[moveKey(target.move)] ?? null }
          : null;
      return recommendOverlay(candidates, shown, board);
    })();
    return operating ? { ...overlay, dim: 0, litUnits: null } : overlay;
  }, [
    open,
    tab,
    target,
    candidates,
    moveFacts,
    strategy,
    layers,
    analysis,
    threatStyle,
    operating,
    board,
  ]);
};
