import { Stack, Text } from "@mantine/core";
import {
  COUNTER_TEXT,
  formatG,
  KILL_TEXT,
  propertyAt,
  propertyLabel,
  unitName,
} from "../../labels";
import type { BoardView } from "../../overlay/model";
import type { Exposure, MoveFacts, ProposedMove } from "../../types";
import { HpCard } from "../HpCard";
import { PropertyIcon, UnitIcon } from "../icons";
import { card, cardIcon, cards, cardValue, cardWide } from "../parts.css";

interface MoveDetailProps {
  move: ProposedMove;
  facts: MoveFacts;
  board: BoardView;
}

const exposureText = (exposure: Exposure): string => {
  if (exposure.attackers === 0) return "届く敵はいません。";
  const need =
    exposure.attackers_to_kill === null
      ? "すべてに攻撃されても残る見込みです（乱数を除く）。"
      : `${exposure.attackers_to_kill} 部隊に攻撃されると倒されます。`;
  return `敵 ${exposure.attackers} 部隊の攻撃が届きます。${need}`;
};

/** 手の事実のコンポーネント。攻撃、占領、生産の結果を、大きな数値のカードで見せます。 */
export const MoveDetail = ({ move, facts, board }: MoveDetailProps) => {
  const { combat, capture, production, exposure } = facts;
  const unitOf = (id: string) => board.units.find((unit) => unit.id === id);
  const actor = "unit" in move ? unitOf(move.unit) : undefined;
  const enemy = move.kind === "attack" ? unitOf(move.target) : undefined;
  const site = "to" in move ? propertyAt(board.properties, move.to) : null;

  return (
    <Stack gap="xs">
      <div className={cards}>
        {combat && enemy && (
          <HpCard
            side="敵"
            unit={enemy}
            change={combat.enemy}
            loss={combat.dealt_value}
            note={KILL_TEXT[combat.kill]}
          />
        )}
        {combat && actor && (
          <HpCard
            side="自軍"
            unit={actor}
            change={combat.own}
            loss={combat.received_value}
            note={COUNTER_TEXT[combat.counter]}
          />
        )}
        {capture && site && (
          <div className={card}>
            <span className={cardIcon}>
              <PropertyIcon property={site} size={38} />
            </span>
            <Text size="xs" c="dimmed" truncate>
              {capture.repair ? "修復する" : "占領する"} {propertyLabel(site)}
            </Text>
            <div className={cardValue}>
              <Text span size="xs" c="dimmed" mr={4}>
                耐久
              </Text>
              {capture.points_before} → {capture.points_after}
            </div>
            <Text size="xs" className={cardWide}>
              {capture.turns_to_complete <= 1
                ? "この手番で終わります"
                : `この手番を含めて、あと ${capture.turns_to_complete} 手番`}
            </Text>
          </div>
        )}
        {production && move.kind === "produce" && (
          <div className={card}>
            <span className={cardIcon}>
              <UnitIcon type={move.unit_type} faction={board.faction} size={38} />
            </span>
            <Text size="xs" c="dimmed" truncate>
              {unitName(move.unit_type)}を生産
            </Text>
            <div className={cardValue}>{formatG(production.cost)}</div>
            <Text size="xs" className={cardWide}>
              残る資金 {formatG(production.funds_after)}
            </Text>
          </div>
        )}
      </div>
      {exposure && (
        <Text size="xs" c="dimmed">
          次の敵手番の見積もり: {exposureText(exposure)}
        </Text>
      )}
    </Stack>
  );
};
