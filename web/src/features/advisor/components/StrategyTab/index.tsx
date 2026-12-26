import { Accordion, Button, Group, Stack, Table, Text } from "@mantine/core";
import type { ReactNode } from "react";
import { useBoardView } from "../../hooks";
import { formatCell, formatG, propertyAt, unitName } from "../../labels";
import { sameCell } from "../../moves";
import type { BoardView } from "../../overlay/model";
import type { StrategyLayers } from "../../overlay/strategy";
import { useAdvisorStore } from "../../store/advisorStore";
import type {
  BoardAnalysis,
  CaptureTarget,
  Cell,
  DefenseTarget,
  OperationRef,
  OperationView,
  PlanChanges,
  ProductionPlan,
  Shortfall,
  VictoryPlan,
} from "../../types";
import { AnswerView } from "../AnswerView";
import { Assumptions } from "../Assumptions";
import { PropertyIcon, UnitIcon } from "../icons";
import { PlannedView } from "../PlannedView";
import { list, mark } from "../parts.css";
import { Section } from "../Section";
import { TargetRow } from "../TargetRow";

/** 両軍の形勢。場所に関わらないので、マップでなく数値で並べる */
const Standing = ({ analysis }: { analysis: BoardAnalysis }) => {
  const { own, enemy } = analysis;
  const rows: [string, string, string][] = [
    ["収入（1 手番）", formatG(own.income), formatG(enemy.income)],
    ["拠点", String(own.properties), String(enemy.properties)],
    ["部隊の総額", formatG(own.army_value), formatG(enemy.army_value)],
  ];
  return (
    <Table aria-label="形勢" verticalSpacing={2} horizontalSpacing={6}>
      <Table.Thead>
        <Table.Tr>
          <Table.Th />
          <Table.Th ta="right">自軍</Table.Th>
          <Table.Th ta="right">敵</Table.Th>
        </Table.Tr>
      </Table.Thead>
      <Table.Tbody>
        {rows.map(([name, ownValue, enemyValue]) => (
          <Table.Tr key={name}>
            <Table.Th scope="row">
              <Text size="xs">{name}</Text>
            </Table.Th>
            <Table.Td ta="right">{ownValue}</Table.Td>
            <Table.Td ta="right">{enemyValue}</Table.Td>
          </Table.Tr>
        ))}
      </Table.Tbody>
    </Table>
  );
};

const Victory = ({ victory }: { victory: VictoryPlan }) => (
  <>
    <Text size="sm">{victory.route}</Text>
    {victory.stage && <Text size="xs">今の段階: {victory.stage}</Text>}
    {victory.blocked && <Text size="xs">進めない理由: {victory.blocked}</Text>}
  </>
);

const LAYERS: { key: keyof StrategyLayers; label: string }[] = [
  { key: "take", label: "取る" },
  { key: "hold", label: "守る" },
  { key: "make", label: "作る" },
  { key: "advance", label: "進む" },
];

/** マップに出す種類の切り替え */
const LayerToggles = () => {
  const layers = useAdvisorStore((state) => state.strategyLayers);
  const toggleLayer = useAdvisorStore((state) => state.toggleStrategyLayer);
  return (
    <Group gap={6}>
      {LAYERS.map(({ key, label }) => (
        <Button
          key={key}
          size="compact-sm"
          variant={layers[key] ? "white" : "default"}
          aria-pressed={layers[key]}
          onClick={() => toggleLayer(key)}
        >
          {label}
        </Button>
      ))}
    </Group>
  );
};

interface BaseRowProps {
  kind: "capture" | "defense";
  at: Cell;
  terrain: string;
  board: BoardView;
  badge?: ReactNode;
  result: ReactNode;
  details: string;
}

const BaseRow = ({ kind, at, terrain, board, badge, result, details }: BaseRowProps) => {
  const pinned = useAdvisorStore((state) => state.pinned);
  const property = propertyAt(board.properties, at);
  return (
    <TargetRow
      target={{ kind, at }}
      selected={pinned?.kind === kind && sameCell(pinned.at, at)}
      mark={badge}
      icon={property && <PropertyIcon property={property} />}
      result={
        <Text span size="xs" ta="right">
          {result}
        </Text>
      }
    >
      <Text span size="sm">
        {terrain} {formatCell(at)}
      </Text>
      <Text span size="xs" c="dimmed" display="block">
        {details}
      </Text>
    </TargetRow>
  );
};

const turnsText = (turns: number | undefined) => (turns === undefined ? "—" : `約 ${turns} 手番`);

const CaptureRow = ({ target, number, board }: CaptureRowProps) => (
  <BaseRow
    kind="capture"
    at={target.at}
    terrain={target.terrain}
    board={board}
    badge={number && <span className={mark.gold}>{number}</span>}
    details={[...target.reasons, `担当 ${target.units.length} 部隊`].join("・")}
    result={
      <>
        自軍 {turnsText(target.own?.turns)}
        {target.enemy && (
          <>
            <br />敵 {turnsText(target.enemy.turns)}
          </>
        )}
      </>
    }
  />
);

interface CaptureRowProps {
  target: CaptureTarget;
  /** V4 の優先順。計画にない拠点には付けない */
  number?: number;
  board: BoardView;
}

const DefenseRow = ({ target, planned, board }: DefenseRowProps) => (
  <BaseRow
    kind="defense"
    at={target.at}
    terrain={target.terrain}
    board={board}
    badge={planned && <span className={mark.shield}>{target.enemy?.turns ?? "−"}</span>}
    details={[
      `失うと収入が ${formatG(target.income)} 減る`,
      ...(target.production_site ? ["部隊を作れる施設が減る"] : []),
      ...(planned ? [`守り ${target.units.length} 部隊`] : []),
    ].join("・")}
    result={target.enemy ? <>敵 {turnsText(target.enemy.turns)}</> : "当面は取られない"}
  />
);

interface DefenseRowProps {
  target: DefenseTarget;
  planned: boolean;
  board: BoardView;
}

const Production = ({ production, board }: { production: ProductionPlan; board: BoardView }) => (
  <Stack gap={4}>
    {production.now.length === 0 && (
      <Text size="sm" c="dimmed">
        この手番は何も作りません
      </Text>
    )}
    {production.now.map(({ move, label, cost, purpose }) => (
      <Group key={label} gap="xs" wrap="nowrap">
        {move.kind === "produce" && <UnitIcon type={move.unit_type} faction={board.faction} />}
        <div>
          <Text size="sm">
            {label}（{formatG(cost)}）
          </Text>
          <Text size="xs" c="dimmed">
            {purpose
              ? `${purpose.operation} ${formatCell(purpose.anchor)} の${purpose.slot}`
              : "目的の記録なし"}
          </Text>
        </div>
      </Group>
    ))}
    <Text size="xs">残る資金 {formatG(production.funds_left)}</Text>
    {production.saving && (
      <Text size="xs">
        後の購入のために {formatG(production.saving.amount)} を取り置き
        {production.saving.unit_types.length > 0 &&
          `（${production.saving.unit_types.map(unitName).join("、")}）`}
      </Text>
    )}
    <Text size="xs" c="dimmed">
      次の手番以降
    </Text>
    <PlannedView planned={production.later}>
      {(later) =>
        later.map((purchase) => (
          <Text size="xs" key={`${purchase.turns_ahead}-${purchase.label}`}>
            {purchase.turns_ahead} 手番後: {purchase.label}（{formatG(purchase.cost)}、
            {purchase.operation} {formatCell(purchase.anchor)}）
          </Text>
        ))
      }
    </PlannedView>
    {production.unfilled.map((need) => (
      <Text size="xs" key={`${need.operation}-${need.slot}-${formatCell(need.anchor)}`}>
        不足: {need.operation} {formatCell(need.anchor)} の{need.slot} {need.amount}（{need.reason}
        ）
      </Text>
    ))}
  </Stack>
);

const shortfallText = (shortfall: Shortfall): string | null => {
  const parts = [
    shortfall.transport_slots > 0 &&
      `輸送 ${shortfall.transport_slots} 枠${shortfall.transport ? `（${unitName(shortfall.transport)}）` : ""}`,
    shortfall.capturers > 0 && `占領役 ${shortfall.capturers}`,
    shortfall.ground_combat > 0 && `運ぶ戦闘部隊 ${shortfall.ground_combat}`,
    shortfall.combat > 0 && `戦闘部隊 ${shortfall.combat}`,
  ].filter(Boolean);
  if (parts.length === 0) return null;
  const budget = shortfall.budget > 0 ? `（約 ${formatG(shortfall.budget)}）` : "";
  return `足りない戦力: ${parts.join("、")}${budget}`;
};

const Operations = ({ operations }: { operations: OperationView[] }) => (
  <Accordion variant="contained">
    {operations.map((operation) => {
      const { assigned } = operation;
      const lines = [
        operation.stage,
        operation.decision && `判断: ${operation.decision}`,
        operation.reason && `理由: ${operation.reason}`,
        operation.blocked && `進めない理由: ${operation.blocked}`,
        `割り当て: 占領役 ${assigned.capturers}、戦闘 ${assigned.combat}、輸送 ${assigned.transports}`,
        operation.shortfall && shortfallText(operation.shortfall),
        operation.turns_to_complete !== null &&
          `目標をすべて取るまで: 約 ${operation.turns_to_complete} 手番（今の見込み）`,
      ].filter((line): line is string => Boolean(line));
      return (
        <Accordion.Item key={operation.id} value={String(operation.id)}>
          <Accordion.Control>
            <Text size="sm">
              {operation.purpose} {formatCell(operation.anchor)}
            </Text>
          </Accordion.Control>
          <Accordion.Panel>
            {lines.map((line) => (
              <Text size="xs" key={line}>
                {line}
              </Text>
            ))}
          </Accordion.Panel>
        </Accordion.Item>
      );
    })}
  </Accordion>
);

const Changes = ({ changes }: { changes: PlanChanges }) => {
  const names = (operations: OperationRef[]) =>
    operations.map(({ purpose, anchor }) => `${purpose} ${formatCell(anchor)}`).join("、");
  const lines = [
    changes.added.length > 0 && `加わった作戦: ${names(changes.added)}`,
    changes.finished.length > 0 && `終わった作戦: ${names(changes.finished)}`,
    changes.dropped.length > 0 && `やめた作戦: ${names(changes.dropped)}`,
    ...changes.retargeted.map(
      ({ purpose, from, to }) => `${purpose}の地点: ${formatCell(from)} → ${formatCell(to)}`,
    ),
  ].filter((line): line is string => Boolean(line));
  return (lines.length > 0 ? lines : ["変化はありません"]).map((line) => (
    <Text size="xs" key={line}>
      {line}
    </Text>
  ));
};

/**
 * 戦略の欄コンポーネント
 * V4 の数手番先までの方針を出します。V4 の計画にない拠点は、見出しを分けて区別します。
 */
export const StrategyTab = () => {
  const answer = useAdvisorStore((state) => state.strategy);
  const analysis = useAdvisorStore((state) => state.analysis.value);
  const board = useBoardView();

  return (
    <AnswerView answer={answer}>
      {(strategy) => {
        const { production, hold_line: holdLine } = strategy;
        const others = strategy.other_captures.length + strategy.other_threats.length;
        const estimated = production.status === "planned" && production.value.basis === "estimate";
        return (
          <Stack gap="md">
            {analysis && <Standing analysis={analysis} />}
            <Section title="勝ち筋">
              <PlannedView planned={strategy.victory}>
                {(victory) => <Victory victory={victory} />}
              </PlannedView>
            </Section>
            <LayerToggles />
            <Section title="V4 が取る拠点">
              <PlannedView planned={strategy.captures}>
                {(captures) => (
                  <ul className={list} aria-label="V4 が取る拠点">
                    {captures.map((target, i) => (
                      <CaptureRow
                        key={formatCell(target.at)}
                        target={target}
                        number={i + 1}
                        board={board}
                      />
                    ))}
                  </ul>
                )}
              </PlannedView>
            </Section>
            <Section title="V4 が守る拠点">
              <PlannedView planned={strategy.defenses}>
                {(defenses) => (
                  <ul className={list} aria-label="V4 が守る拠点">
                    {defenses.map((target) => (
                      <DefenseRow
                        key={formatCell(target.at)}
                        target={target}
                        planned
                        board={board}
                      />
                    ))}
                  </ul>
                )}
              </PlannedView>
              {holdLine.status === "planned" && (
                <Text size="xs">
                  陣地線: {holdLine.value.cells.length} マス（うち {holdLine.value.needed.length}{" "}
                  マスは、空けると次の敵手番に敵が入れます）
                </Text>
              )}
            </Section>
            {others > 0 && (
              <Section title="V4 の計画にはない拠点（取れそうな所と、危ない所）">
                <ul className={list} aria-label="V4 の計画にはない拠点">
                  {strategy.other_captures.map((target) => (
                    <CaptureRow key={formatCell(target.at)} target={target} board={board} />
                  ))}
                  {strategy.other_threats.map((target) => (
                    <DefenseRow
                      key={formatCell(target.at)}
                      target={target}
                      planned={false}
                      board={board}
                    />
                  ))}
                </ul>
              </Section>
            )}
            <Section title={`今回作る部隊${estimated ? "（見込み）" : ""}`}>
              <PlannedView planned={production}>
                {(plan) => <Production production={plan} board={board} />}
              </PlannedView>
            </Section>
            <Section title="前の手番からの変化">
              <PlannedView planned={strategy.changes}>
                {(changes) => <Changes changes={changes} />}
              </PlannedView>
            </Section>
            <Section title="作戦">
              <PlannedView planned={strategy.operations}>
                {(operations) => <Operations operations={operations} />}
              </PlannedView>
            </Section>
            <Assumptions lines={strategy.assumptions} />
          </Stack>
        );
      }}
    </AnswerView>
  );
};
