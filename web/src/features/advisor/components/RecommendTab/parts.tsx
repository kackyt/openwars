import { Checkbox } from "@mantine/core";
import { useGameStore } from "../../../../store/gameStore";
import { sameMove } from "../../moves";
import type { BoardView } from "../../overlay/model";
import { canAsk, useAdvisorStore } from "../../store/advisorStore";
import type { ProposedMove } from "../../types";
import { UnitIcon } from "../icons";

/** 手をする部隊か、作る部隊の絵 */
export const MoveIcon = ({ move, board }: { move: ProposedMove; board: BoardView }) => {
  if (move.kind === "end_turn") return null;
  const type =
    move.kind === "produce" ? move.unit_type : board.units.find(({ id }) => id === move.unit)?.type;
  return type ? <UnitIcon type={type} faction={board.faction} /> : null;
};

/** 手の比較に入れる印 */
export const CompareBox = ({ move, label }: { move: ProposedMove; label: string }) => {
  const compareList = useAdvisorStore((state) => state.compareList);
  const toggleCompare = useAdvisorStore((state) => state.toggleCompare);
  const askable = useGameStore(canAsk);
  const checked = compareList.some((other) => sameMove(other, move));
  return (
    <Checkbox
      size="xs"
      aria-label={`${label}を比べる`}
      title="比べる"
      checked={checked}
      disabled={!askable}
      onChange={() => toggleCompare(move)}
    />
  );
};

/** 作戦の旗。色は置いた場所の文字に合わせる */
export const PlanFlag = () => (
  <svg width="12" height="14" viewBox="0 0 12 14" fill="currentColor" aria-hidden="true">
    <path d="M1 0h1.6v14H1zM3.4 1H12L9.6 4.2 12 7.4H3.4z" />
  </svg>
);
