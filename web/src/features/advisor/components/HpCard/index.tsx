import { Text } from "@mantine/core";
import type { UnitData } from "../../../../types/game";
import { formatG, unitName } from "../../labels";
import { hpText } from "../../overlay/model";
import type { HpChange } from "../../types";
import { UnitIcon } from "../icons";
import { card, cardIcon, cardValue, cardWide, cell, cells } from "../parts.css";

interface HpCardProps {
  side: "敵" | "自軍";
  unit: UnitData;
  change: HpChange;
  /** 損害の期待値（G） */
  loss: number;
  note?: string;
}

const SCALE = Array.from({ length: 10 }, (_, i) => i + 1);

/**
 * HP の変化のカードコンポーネント
 * ゲーム画面と同じ 10 段階の HP を大きく、G に直した損害を小さく示します。
 */
export const HpCard = ({ side, unit, change, loss, note }: HpCardProps) => {
  const hp = hpText(change);
  const stateOf = (step: number) => {
    if (step <= hp.min) return "left";
    return step <= hp.max ? "maybe" : "lost";
  };

  return (
    <div className={card}>
      <span className={cardIcon}>
        <UnitIcon type={unit.type} faction={unit.faction} size={38} />
      </span>
      <Text size="xs" c="dimmed" truncate>
        {side} {unitName(unit.type)}
      </Text>
      <div className={cardValue}>
        <Text span size="xs" c="dimmed" mr={4}>
          HP
        </Text>
        <span>{hp.text}</span>
      </div>
      <div className={cells} data-testid="hp-cells" aria-hidden="true">
        {SCALE.map((step) => (
          <i key={step} className={cell[stateOf(step)]} data-testid={`hp-${stateOf(step)}`} />
        ))}
      </div>
      <Text size="xs" c="dimmed" className={cardWide}>
        {loss > 0 ? `損害 約 ${formatG(loss)}` : "損害なし"}
      </Text>
      {note && (
        <Text size="xs" className={cardWide}>
          {note}
        </Text>
      )}
    </div>
  );
};
