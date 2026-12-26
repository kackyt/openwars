/**
 * @file useOverlay.ts
 * @description 今の欄と、触れているか選んだ対象から、マップに重ねる印を求めます。
 */
import { useMemo } from "react";
import { useGameStore } from "../../../store/gameStore";
import { useBoardView } from "../hooks";
import { moveKey } from "../moves";
import { useAdvisorStore } from "../store/advisorStore";
import { EMPTY_OVERLAY, type OverlayModel } from "./model";
import { recommendOverlay } from "./recommend";
import { strategyOverlay } from "./strategy";
import { threatOverlay } from "./threat";

export const useOverlay = (): OverlayModel => {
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
