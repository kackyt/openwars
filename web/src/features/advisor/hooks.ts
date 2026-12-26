/**
 * @file hooks.ts
 * @description 助言の画面とマップが、今の盤面と選んだ対象を読むための hook。
 */
import { useMemo } from "react";
import { FACTION_BLUE, FACTION_GREEN, PHASE_P1 } from "../../constants/mappings";
import { useGameStore } from "../../store/gameStore";
import { moveKey } from "./moves";
import type { BoardView } from "./overlay/model";
import { useAdvisorStore } from "./store/advisorStore";
import type { MoveFacts, ProposedMove } from "./types";

/** 手番の軍から見た今の盤面。 */
export const useBoardView = (): BoardView => {
  const units = useGameStore((state) => state.unitData);
  const properties = useGameStore((state) => state.propertyData);
  const phase = useGameStore((state) => state.turnInfo?.phase);
  return useMemo(
    () => ({ units, properties, faction: phase === PHASE_P1 ? FACTION_GREEN : FACTION_BLUE }),
    [units, properties, phase],
  );
};

/** おすすめの欄で選んでいる手。選んでいなければ、V4 の手。 */
export const useSelectedMove = (): { move: ProposedMove; facts: MoveFacts | null } | null => {
  const pinned = useAdvisorStore((state) => state.pinned);
  const candidates = useAdvisorStore((state) => state.candidates.value);
  const moveFacts = useAdvisorStore((state) => state.moveFacts);
  const move = pinned?.kind === "move" ? pinned.move : candidates?.[0]?.move;
  return useMemo(
    () => (move ? { move, facts: moveFacts[moveKey(move)] ?? null } : null),
    [move, moveFacts],
  );
};
