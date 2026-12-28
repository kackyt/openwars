import { ScrollArea, Table, Text } from "@mantine/core";
import type { ReactNode } from "react";
import { COUNTER_TEXT, formatG, ILLEGAL_TEXT, KILL_TEXT } from "../../labels";
import { hpText } from "../../overlay/model";
import type { ComparedMove, MoveFacts } from "../../types";

interface CompareTableProps {
  moves: ComparedMove[];
  /** 合法な手の列の下に置く操作 */
  renderAction?: (move: ComparedMove, index: number) => ReactNode;
}

/** 比べる項目。値がなければ null。estimate は、次の敵手番の見積もり */
const ROWS: { name: string; estimate?: boolean; of: (facts: MoveFacts) => ReactNode }[] = [
  { name: "敵の HP", of: ({ combat }) => combat && hpText(combat.enemy).text },
  { name: "自軍の HP", of: ({ combat }) => combat && hpText(combat.own).text },
  { name: "撃破の見込み", of: ({ combat }) => combat && KILL_TEXT[combat.kill] },
  { name: "反撃", of: ({ combat }) => combat && COUNTER_TEXT[combat.counter] },
  {
    name: "与える・受ける損害",
    of: ({ combat }) =>
      combat && (
        <Text size="xs" c="dimmed">
          約 {formatG(combat.dealt_value)} / 約 {formatG(combat.received_value)}
        </Text>
      ),
  },
  {
    name: "占領の進み",
    of: ({ capture }) =>
      capture &&
      `耐久 ${capture.points_before} → ${capture.points_after}（あと ${capture.turns_to_complete} 手番）`,
  },
  { name: "費用", of: ({ production }) => production && formatG(production.cost) },
  { name: "残る資金", of: ({ production }) => production && formatG(production.funds_after) },
  {
    name: "地形の防御",
    of: ({ defense_bonus: bonus }) => (bonus === null ? null : `${bonus}%`),
  },
  {
    name: "届く敵の数",
    estimate: true,
    of: ({ exposure }) => exposure && `${exposure.attackers} 部隊`,
  },
  {
    name: "一番痛い 1 発",
    estimate: true,
    of: ({ exposure }) => exposure && `HP ${hpText(exposure.hardest_hit).text}`,
  },
  {
    name: "倒されそうか",
    estimate: true,
    of: ({ exposure }) => exposure && (exposure.predicted_loss ? "倒されそう" : "残りそう"),
  },
];

/**
 * 手の比較の表コンポーネント
 * 手を列に並べ、同じ項目で比べます。どの手にも関係のない項目は出しません。
 */
export const CompareTable = ({ moves, renderAction }: CompareTableProps) => {
  const rows = ROWS.map((row) => ({
    ...row,
    values: moves.map(({ facts }) => facts && row.of(facts)),
  })).filter(({ values }) => values.some((value) => value !== null));
  const rowCount = rows.length + (renderAction ? 2 : 1);

  /** 合法でない手は、すべての行の代わりに理由を 1 つ出す */
  const reasonCell = (move: ComparedMove, i: number) => (
    // 同じ手を 2 度比べることもあるので、並び順も鍵に含める
    <Table.Td key={`${i}-${move.label}`} rowSpan={rowCount} data-illegal>
      <Text size="sm">{move.illegal ? ILLEGAL_TEXT[move.illegal] : "比べられません"}</Text>
    </Table.Td>
  );

  const allRows = [
    ...rows,
    {
      name: "おすすめ順",
      estimate: false,
      values: moves.map(({ facts, candidate_rank: rank }) =>
        facts ? (rank === null ? "候補外" : `${rank} 位`) : null,
      ),
    },
  ];

  return (
    <ScrollArea>
      <Table aria-label="手の比較" withColumnBorders verticalSpacing={4} horizontalSpacing={8}>
        <Table.Thead>
          <Table.Tr>
            <Table.Th />
            {moves.map((move, i) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: 同じ手を 2 度比べることもあり、列の並びは変わらない
              <Table.Th key={`${i}-${move.label}`}>
                <Text size="xs">{move.label}</Text>
              </Table.Th>
            ))}
          </Table.Tr>
        </Table.Thead>
        <Table.Tbody>
          {allRows.map(({ name, estimate, values }, rowIndex) => (
            <Table.Tr key={name}>
              <Table.Th scope="row">
                <Text size="xs">{name}</Text>
                {estimate && (
                  <Text size="xs" c="dimmed">
                    見積もり
                  </Text>
                )}
              </Table.Th>
              {moves.map((move, i) => {
                if (!move.facts) return rowIndex === 0 ? reasonCell(move, i) : null;
                return (
                  // biome-ignore lint/suspicious/noArrayIndexKey: 列の並びは変わらない
                  <Table.Td key={`${i}-${move.label}`}>{values[i] ?? "—"}</Table.Td>
                );
              })}
            </Table.Tr>
          ))}
          {renderAction && (
            <Table.Tr>
              <Table.Td />
              {moves.map((move, i) =>
                move.facts ? (
                  // biome-ignore lint/suspicious/noArrayIndexKey: 列の並びは変わらない
                  <Table.Td key={`${i}-${move.label}`}>{renderAction(move, i)}</Table.Td>
                ) : null,
              )}
            </Table.Tr>
          )}
        </Table.Tbody>
      </Table>
    </ScrollArea>
  );
};
