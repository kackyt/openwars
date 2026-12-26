import { Accordion, Stack, Table, Text } from "@mantine/core";
import { formatCell, RELATION_TEXT } from "../../labels";
import type { ComparedOption, DecidedBy, DecisionReason } from "../../types";

interface DecisionRecordProps {
  reason: DecisionReason;
}

const decidedText = (decided: DecidedBy): string => {
  switch (decided.kind) {
    case "only_option":
      return "ほかに候補がありませんでした";
    case "key":
      return `${decided.name}（1 位は ${decided.chosen}、次点は ${decided.runner_up}）`;
    case "tie":
      return `すべて同じ値でした。${decided.rule}`;
    case "rule":
      return `比較ではなく、規則で決めました。${decided.rule}`;
  }
};

const Option = ({ option }: { option: ComparedOption }) => (
  <Stack gap={2}>
    <Text size="xs" c="dimmed">
      {RELATION_TEXT[option.relation]}
    </Text>
    <Text size="sm">{option.label}</Text>
    {option.follow_up && <Text size="xs">続けて {option.follow_up}</Text>}
    <Table verticalSpacing={2} horizontalSpacing={4}>
      <Table.Tbody>
        {option.keys.map((key) => (
          <Table.Tr key={key.name}>
            <Table.Td>
              <Text size="xs">{key.name}</Text>
            </Table.Td>
            <Table.Td ta="right">
              <Text size="xs">{key.text ?? key.value}</Text>
            </Table.Td>
            <Table.Td>
              <Text size="xs" c="dimmed">
                {key.better === "higher" ? "大きいほどよい" : "小さいほどよい"}
              </Text>
            </Table.Td>
          </Table.Tr>
        ))}
        {option.parts.map((part) => (
          <Table.Tr key={`内訳-${part.name}`}>
            <Table.Td pl="md">
              <Text size="xs" c="dimmed">
                内訳: {part.name}
              </Text>
            </Table.Td>
            <Table.Td ta="right">
              <Text size="xs" c="dimmed">
                {part.value}
              </Text>
            </Table.Td>
            <Table.Td />
          </Table.Tr>
        ))}
      </Table.Tbody>
    </Table>
  </Stack>
);

/**
 * 判断の記録コンポーネント
 * V4 が手を決めたときの記録を、エンジンの出力のまま見せます。
 * 説明が正しいかを、プレイヤーが確かめられるようにするためのものです。
 */
export const DecisionRecord = ({ reason }: DecisionRecordProps) => {
  const { mission, operation, production, detail } = reason;
  const lines = [
    reason.priority && `優先度: ${reason.priority}`,
    mission &&
      `任務: ${mission.kind}（${mission.phase}）${mission.target ? `、目標 ${formatCell(mission.target)}` : ""}`,
    operation &&
      `作戦: ${operation.purpose} ${formatCell(operation.anchor)}（${operation.continued ? "前の手番からの続き" : "この手番に立てた計画"}）`,
    production &&
      `生産の目的: ${production.operation} ${formatCell(production.anchor)} の${production.slot}`,
    reason.score !== null && `戦術の点数: ${reason.score}（勝率ではありません）`,
  ].filter((line): line is string => Boolean(line));

  return (
    <Accordion variant="contained">
      <Accordion.Item value="record">
        <Accordion.Control>
          <Text size="sm">判断の記録</Text>
        </Accordion.Control>
        <Accordion.Panel>
          <Stack gap="xs">
            {lines.map((line) => (
              <Text size="xs" key={line}>
                {line}
              </Text>
            ))}
            {detail?.need && (
              <Text size="xs">
                埋めたい不足: {detail.need.role}があと {detail.need.missing}
              </Text>
            )}
            {detail ? (
              <>
                <Text size="xs">決め手: {decidedText(detail.decided_by)}</Text>
                {detail.options.map((option, i) => (
                  // biome-ignore lint/suspicious/noArrayIndexKey: 記録の並びは変わらず、同じ表記の手もある
                  <Option key={`${i}-${option.label}`} option={option} />
                ))}
              </>
            ) : (
              <Text size="xs">{reason.detail_summary}</Text>
            )}
          </Stack>
        </Accordion.Panel>
      </Accordion.Item>
    </Accordion>
  );
};
