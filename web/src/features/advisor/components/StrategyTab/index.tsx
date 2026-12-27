import { Button, Group, Stack, Table, Text } from "@mantine/core";
import type { ReactNode } from "react";
import { useBoardView } from "../../hooks";
import { formatCell, formatG, propertyAt, unitName } from "../../labels";
import { sameCell } from "../../moves";
import type { BoardView } from "../../overlay/model";
import type { StrategyLayers } from "../../overlay/strategy";
import { useAdvisorStore } from "../../store/advisorStore";
import type {
  CaptureTarget,
  Cell,
  DefenseTarget,
  LaterPurchase,
  ProductionPlan,
  VictoryPlan,
} from "../../types";
import { AnswerView } from "../AnswerView";
import { PropertyIcon, UnitIcon } from "../icons";
import { list, mark } from "../parts.css";
import { Section } from "../Section";
import { TargetRow } from "../TargetRow";
import * as css from "./index.css";
import { Regions } from "./Regions";
import { Standing } from "./Standing";

const Victory = ({ victory }: { victory: VictoryPlan }) => (
  <Text size="sm">{victory.route}を目指しましょう。</Text>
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
  /** 持ち主が変わると何が起きるか。大きいものから */
  stakes: string[];
  /** 向かっている部隊など、補足 */
  note?: string;
}

const BaseRow = ({ kind, at, terrain, board, badge, result, stakes, note }: BaseRowProps) => {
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
      <span className={css.stake}>{stakes[0]}</span>
      {[...stakes.slice(1), ...(note ? [note] : [])].map((line) => (
        <span key={line} className={css.stakeNote}>
          {line}
        </span>
      ))}
    </TargetRow>
  );
};

const turnsText = (turns: number) => `約 ${turns} 手番`;

interface CaptureRowProps {
  target: CaptureTarget;
  /** 重要な順。マップの印と同じ番号 */
  number: number;
  board: BoardView;
}

const CaptureRow = ({ target, number, board }: CaptureRowProps) => (
  <BaseRow
    kind="capture"
    at={target.at}
    terrain={target.terrain}
    board={board}
    badge={<span className={mark.gold}>{number}</span>}
    stakes={target.reasons}
    note={
      target.held_by
        ? `敵の${unitName(target.held_by.unit_type)}がいます。先に倒す必要があります`
        : undefined
    }
    result={target.own && turnsText(target.own.turns)}
  />
);

const DefenseRow = ({ target, board }: { target: DefenseTarget; board: BoardView }) => (
  <BaseRow
    kind="defense"
    at={target.at}
    terrain={target.terrain}
    board={board}
    badge={<span className={mark.shield}>{target.enemy.turns}</span>}
    stakes={target.reasons}
    note={target.attackers > 1 ? `敵の歩兵 ${target.attackers} 部隊が向かっています` : undefined}
    result={turnsText(target.enemy.turns)}
  />
);

/** 同じ兵種で目的も同じ購入をまとめたもの */
interface Order {
  unitType: string;
  count: number;
  cost: number;
  /** 何をする部隊か。記録がなければ null */
  aim: string | null;
  /** 倒そうとしている敵の兵種 */
  targets: string[];
}

const ordersOf = ({ now }: ProductionPlan): Order[] => {
  const orders = new Map<string, Order>();
  for (const { move, cost, purpose } of now) {
    if (move.kind !== "produce") continue;
    const aim = purpose?.aim ?? null;
    const key = `${move.unit_type}/${aim}`;
    const order = orders.get(key) ?? {
      unitType: move.unit_type,
      count: 0,
      cost: 0,
      aim,
      targets: [],
    };
    order.count += 1;
    order.cost += cost;
    order.targets = [...new Set([...order.targets, ...(purpose?.targets ?? [])])];
    orders.set(key, order);
  }
  return [...orders.values()];
};

/** この手番に買う部隊と、その目的の表 */
const Orders = ({ orders, board }: { orders: Order[]; board: BoardView }) => (
  <Table
    aria-label="作るとよい部隊"
    verticalSpacing={8}
    horizontalSpacing={6}
    className={css.orders}
  >
    <Table.Thead>
      <Table.Tr>
        <Table.Th className={css.unitColumn}>部隊</Table.Th>
        <Table.Th className={css.costColumn}>費用</Table.Th>
        <Table.Th>買う目的</Table.Th>
      </Table.Tr>
    </Table.Thead>
    <Table.Tbody>
      {orders.map(({ unitType, count, cost, aim, targets }) => (
        <Table.Tr key={`${unitType}/${aim}`}>
          <Table.Td>
            <span className={css.unit}>
              <UnitIcon type={unitType} faction={board.faction} />
              <span>
                {unitName(unitType)} ×{count}
              </span>
            </span>
          </Table.Td>
          <Table.Td className={css.cost}>{formatG(cost)}</Table.Td>
          <Table.Td>
            <span className={css.aim}>{aim ?? "—"}</span>
            {targets.length > 0 && (
              <span className={css.targets}>狙う敵: {targets.map(unitName).join("、")}</span>
            )}
          </Table.Td>
        </Table.Tr>
      ))}
    </Table.Tbody>
  </Table>
);

/** 資金を使わずに残す理由を 1 文にする。ためないときは null */
const savingText = ({ saving, now }: ProductionPlan): string | null => {
  if (!saving) return null;
  const names = saving.unit_types.map(unitName).join("、");
  if (!names) return `${formatG(saving.amount)} は、次の手番のために残しましょう。`;
  // 作る部隊がないときは、残す金額は手元の資金そのものなので言わない
  if (now.length === 0) return `この手番は作らず、${names}を買う資金をためましょう。`;
  return `${names}を買うために、${formatG(saving.amount)} は使わずに残しましょう。`;
};

/** 次の手番以降に買う部隊を、手番ごとに 1 行へまとめた表 */
const Later = ({ purchases }: { purchases: LaterPurchase[] }) => {
  const turns = new Map<number, { counts: Map<string, number>; cost: number }>();
  for (const { turns_ahead, unit_type, cost } of purchases) {
    const turn = turns.get(turns_ahead) ?? { counts: new Map<string, number>(), cost: 0 };
    turn.counts.set(unit_type, (turn.counts.get(unit_type) ?? 0) + 1);
    turn.cost += cost;
    turns.set(turns_ahead, turn);
  }
  return (
    <>
      <Text size="sm" fw={700} mt={8}>
        次の手番以降の目安
      </Text>
      <Table aria-label="次の手番以降の目安" horizontalSpacing={6} className={css.orders}>
        <Table.Thead>
          <Table.Tr>
            <Table.Th className={css.turnColumn}>いつ</Table.Th>
            <Table.Th>買う予定の部隊</Table.Th>
            <Table.Th className={css.costColumn}>費用</Table.Th>
          </Table.Tr>
        </Table.Thead>
        <Table.Tbody>
          {[...turns]
            .sort(([a], [b]) => a - b)
            .map(([turnsAhead, { counts, cost }]) => (
              <Table.Tr key={turnsAhead}>
                <Table.Td>{turnsAhead} 手番後</Table.Td>
                <Table.Td>
                  {[...counts].map(([type, count]) => `${unitName(type)} ×${count}`).join("、")}
                </Table.Td>
                <Table.Td className={css.cost}>{formatG(cost)}</Table.Td>
              </Table.Tr>
            ))}
        </Table.Tbody>
      </Table>
    </>
  );
};

const Production = ({ production, board }: { production: ProductionPlan; board: BoardView }) => {
  const orders = ordersOf(production);
  const { later, basis } = production;
  const saving = savingText(production);
  return (
    <Stack gap={6}>
      {basis === "estimate" && (
        <Text size="xs" c="dimmed">
          部隊を動かすと変わります。
        </Text>
      )}
      {orders.length > 0 && <Orders orders={orders} board={board} />}
      {orders.length === 0 && !saving && (
        <Text size="sm" c="dimmed">
          この手番は、作らずに資金をためるのがおすすめです。
        </Text>
      )}
      {saving && <Text size="sm">{saving}</Text>}
      {later.status === "planned" && <Later purchases={later.value} />}
    </Stack>
  );
};

/**
 * 戦略の欄コンポーネント
 * プレイヤーが次に何をするとよいかを出します。AI の内部の記録（作戦や不足など）は出しません。
 */
export const StrategyTab = () => {
  const answer = useAdvisorStore((state) => state.strategy);
  const analysis = useAdvisorStore((state) => state.analysis.value);
  const board = useBoardView();

  return (
    <AnswerView answer={answer}>
      {(strategy) => {
        const { victory, production, hold_line: holdLine } = strategy;
        const captures = strategy.captures.status === "planned" ? strategy.captures.value : [];
        const defenses = strategy.defenses.status === "planned" ? strategy.defenses.value : [];
        return (
          <Stack gap="md">
            {analysis && <Standing analysis={analysis} faction={board.faction} />}
            <Regions regions={strategy.regions ?? []} faction={board.faction} />
            {victory.status === "planned" && (
              <Section title="勝ち方">
                <Victory victory={victory.value} />
              </Section>
            )}
            <LayerToggles />
            <Section title="取りたい拠点">
              {captures.length === 0 ? (
                <Text size="sm" c="dimmed">
                  今は、すぐに取りに行ける拠点はありません。
                </Text>
              ) : (
                <>
                  <Text size="xs" c="dimmed">
                    歩兵を向かわせたい中で、取ると特に有利になる拠点です。
                  </Text>
                  <ul className={list} aria-label="取りたい拠点">
                    {captures.map((target, i) => (
                      <CaptureRow
                        key={formatCell(target.at)}
                        target={target}
                        number={i + 1}
                        board={board}
                      />
                    ))}
                  </ul>
                </>
              )}
            </Section>
            <Section title="守りたい拠点">
              {defenses.length === 0 ? (
                <Text size="sm" c="dimmed">
                  今のところ、敵に取られそうな拠点はありません。
                </Text>
              ) : (
                <>
                  <Text size="xs" c="dimmed">
                    敵の歩兵が次に取りに来る拠点です。
                  </Text>
                  <ul className={list} aria-label="守りたい拠点">
                    {defenses.map((target) => (
                      <DefenseRow key={formatCell(target.at)} target={target} board={board} />
                    ))}
                  </ul>
                </>
              )}
              {holdLine.status === "planned" && holdLine.value.needed.length > 0 && (
                <Text size="xs">
                  {holdLine.value.needed.map(formatCell).join("、")}{" "}
                  を空けると、次の敵の手番に敵が入ってきます。
                </Text>
              )}
            </Section>
            {production.status === "planned" && (
              <Section title="この手番に作るとよい部隊">
                <Production production={production.value} board={board} />
              </Section>
            )}
            <Text size="xs" c="dimmed">
              手番の数は、今の盤面から見た見込みです。
            </Text>
          </Stack>
        );
      }}
    </AnswerView>
  );
};
