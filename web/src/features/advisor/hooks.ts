/**
 * @file hooks.ts
 * @description 助言の画面とマップが、今の盤面と選んだ対象を読むための hook。
 */
import { useMemo } from "react";
import { useGameStore } from "../../store/gameStore";
import { moveKey } from "./moves";
import { type BoardView, boardOf } from "./overlay/model";
import { type AnswerSet, keptAnswers, useAdvisorStore } from "./store/advisorStore";
import type { MoveFacts, ProposedMove } from "./types";

/** 手番の軍から見た今の盤面。 */
export const useBoardView = (): BoardView => {
  const unitData = useGameStore((state) => state.unitData);
  const propertyData = useGameStore((state) => state.propertyData);
  const turnInfo = useGameStore((state) => state.turnInfo);
  return useMemo(
    () => boardOf({ unitData, propertyData, turnInfo }),
    [unitData, propertyData, turnInfo],
  );
};

/**
 * 欄とマップに出す答えと、その答えを求めたときの盤面。
 * 手を打った後は、新しい答えがそろうまで前のものを返します。stale は、前のものかどうかです。
 */
export const useShownAnswers = (): AnswerSet & { board: BoardView; stale: boolean } => {
  const kept = useAdvisorStore(keptAnswers);
  const candidates = useAdvisorStore((state) => state.candidates);
  const analysis = useAdvisorStore((state) => state.analysis);
  const strategy = useAdvisorStore((state) => state.strategy);
  const moveFacts = useAdvisorStore((state) => state.moveFacts);
  const board = useBoardView();
  return kept
    ? { ...kept, stale: true }
    : { candidates, analysis, strategy, moveFacts, board, stale: false };
};

/** おすすめの欄で選んでいる手。選んでいなければ、V4 の手。 */
export const useSelectedMove = (): { move: ProposedMove; facts: MoveFacts | null } | null => {
  const pinned = useAdvisorStore((state) => state.pinned);
  const { candidates, moveFacts } = useShownAnswers();
  const move = pinned?.kind === "move" ? pinned.move : candidates.value?.[0]?.move;
  return useMemo(
    () => (move ? { move, facts: moveFacts[moveKey(move)] ?? null } : null),
    [move, moveFacts],
  );
};
