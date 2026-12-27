import { Button, Group, Stack, Table, Text } from "@mantine/core";
import { type ReactNode, useState } from "react";
import { defensesOf } from "../../defenses";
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
  ProductionPlan,
  Region,
  VictoryPlan,
} from "../../types";
import { AnswerView } from "../AnswerView";
import { PropertyIcon, UnitIcon } from "../icons";
import { list, mark } from "../parts.css";
import { Section } from "../Section";
import { TargetRow } from "../TargetRow";

/** 戦力の比率だけを合計100にする。両軍とも不在なら比率は定義しない。 */
const powerRatio = (own: number, enemy: number) => {
  if (own + enemy === 0) return "部隊なし";
  const share = Math.round((100 * own) / (own + enemy));
  return `${share} : ${100 - share}`;
};

/** 地域の範囲は重なり得るので、地域の合計から全体の戦力は求めない。 */
const Regions = ({ regions }: { regions: Region[] }) => {
  const [expanded, setExpanded] = useState(false);
  const pinned = useAdvisorStore((state) => state.pinned);
  if (!regions.length) return null;
  const featured = regions.filter((region) => region.featured);
  const selected = (region: Region) => pinned?.kind === "region" && sameCell(pinned.at, region.at);
  const shown = expanded
    ? regions
    : regions.filter((region) => region.featured || selected(region));
  return (
    <Section title="地域別の戦力比（自軍 : 敵軍）">
      {shown.length === 0 && (
        <Text size="xs" c="dimmed">
          両軍が集まる地域はまだありません。
        </Text>
      )}
      <ul className={list} aria-label="地域別の戦力比">
        {shown.map((region) => (
          <TargetRow
            key={formatCell(region.at)}
            target={{ kind: "region", at: region.at }}
            selected={selected(region)}
            result={
              <Text span size="sm" fw={600}>
                {powerRatio(region.own, region.enemy)}
              </Text>
            }
          >
            <Text span size="sm">
              {formatCell(region.at)} 周辺
            </Text>
          </TargetRow>
        ))}
      </ul>
      {featured.length < regions.length && (
        <Button
          size="compact-xs"
          variant="subtle"
          aria-expanded={expanded}
          onClick={() => setExpanded(!expanded)}
        >
          {expanded ? "代表地域に戻す" : `全地域を見る（${regions.length}）`}
        </Button>
      )}
    </Section>
  );
};

/** 両軍の形勢。場所に関わらないので、マップでなく数値で並べる */
const Standing = ({ analysis }: { analysis: BoardAnalysis }) => {
  const { own, enemy } = analysis;
  const rows: [string, string, string][] = [
    ["収入（1 手番）", formatG(own.income), formatG(enemy.income)],
    ["拠点", String(own.properties), String(enemy.properties)],
    ["部隊の総額", formatG(own.army_value), formatG(enemy.army_value)],
  ];
  return (
    <Section title="形勢判断">
      {/* 総合点は自軍視点の差分。戦力比や勝率とは区別する。 */}
      <Text size="sm" fw={600}>
        全体評価：
        {analysis.v4_score.total_score > 0
          ? "自軍優勢"
          : analysis.v4_score.total_score < 0
            ? "敵軍優勢"
            : "互角"}
        （{analysis.v4_score.total_score.toLocaleString("ja-JP", { signDisplay: "exceptZero" })}{" "}
        点）
      </Text>
      <Text size="sm">戦力比（自軍 : 敵軍） {powerRatio(own.army_value, enemy.army_value)}</Text>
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
    </Section>
  );
};

const Victory = ({ victory }: { victory: VictoryPlan }) => (
  <Text size="sm">{victory.route}を目指しましょう。</Text>
);

/** 一覧に最初から出す、取りたい拠点の数 */
const TOP_CAPTURES = 5;

/** 取りたい拠点の一覧。順番の付いた拠点を先に、まず上位だけを出します。 */
const Captures = ({ targets, numbered, board }: CapturesProps) => {
  const [expanded, setExpanded] = useState(false);
  const rest = targets.length - TOP_CAPTURES;
  return (
    <>
      <ul className={list} aria-label="取りたい拠点">
        {(expanded ? targets : targets.slice(0, TOP_CAPTURES)).map((target, i) => (
          <CaptureRow
            key={formatCell(target.at)}
            target={target}
            number={i < numbered ? i + 1 : undefined}
            board={board}
          />
        ))}
      </ul>
      {rest > 0 && (
        <Button size="compact-xs" variant="subtle" onClick={() => setExpanded(!expanded)}>
          {expanded ? "上位だけにする" : `ほか ${rest} か所も見る`}
        </Button>
      )}
    </>
  );
};

interface CapturesProps {
  targets: CaptureTarget[];
  /** 先頭の何件に順番を付けるか */
  numbered: number;
  board: BoardView;
}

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

interface CaptureRowProps {
  target: CaptureTarget;
  /** 取りに行く順。順番を付けない拠点には渡さない */
  number?: number;
  board: BoardView;
}

const CaptureRow = ({ target, number, board }: CaptureRowProps) => (
  <BaseRow
    kind="capture"
    at={target.at}
    terrain={target.terrain}
    board={board}
    badge={number && <span className={mark.gold}>{number}</span>}
    details={[
      ...target.reasons,
      ...(target.units.length > 0 ? [`向かわせる部隊 ${target.units.length}`] : []),
    ].join("・")}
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

const DefenseRow = ({ target, board }: { target: DefenseTarget; board: BoardView }) => (
  <BaseRow
    kind="defense"
    at={target.at}
    terrain={target.terrain}
    board={board}
    badge={<span className={mark.shield}>{target.enemy?.turns ?? "−"}</span>}
    details={[
      `失うと収入が ${formatG(target.income)} 減る`,
      ...(target.production_site ? ["部隊を作れる施設が減る"] : []),
      ...(target.units.length > 0 ? [`近くの守り ${target.units.length}`] : []),
    ].join("・")}
    result={target.enemy ? <>敵 {turnsText(target.enemy.turns)}</> : "当面は取られない"}
  />
);

/** 同じ兵種の購入をまとめたもの */
interface Order {
  unitType: string;
  count: number;
  cost: number;
  sites: string[];
  purposes: string[];
}

const ordersOf = ({ now }: ProductionPlan): Order[] => {
  const orders = new Map<string, Order>();
  for (const { move, cost, purpose } of now) {
    if (move.kind !== "produce") continue;
    const order = orders.get(move.unit_type) ?? {
      unitType: move.unit_type,
      count: 0,
      cost: 0,
      sites: [],
      purposes: [],
    };
    order.count += 1;
    order.cost += cost;
    order.sites.push(formatCell(move.site));
    if (purpose && !order.purposes.includes(purpose.operation)) {
      order.purposes.push(purpose.operation);
    }
    orders.set(move.unit_type, order);
  }
  return [...orders.values()];
};

const Production = ({ production, board }: { production: ProductionPlan; board: BoardView }) => {
  const orders = ordersOf(production);
  const { saving, later, funds_left: left } = production;
  return (
    <Stack gap={4}>
      {orders.length === 0 ? (
        <Text size="sm" c="dimmed">
          この手番は、作らずに資金をためるのがおすすめです。
        </Text>
      ) : (
        <ul className={list} aria-label="作るとよい部隊">
          {orders.map((order) => (
            <li key={order.unitType}>
              <Group gap="xs" wrap="nowrap">
                <UnitIcon type={order.unitType} faction={board.faction} />
                <div>
                  <Text size="sm">
                    {unitName(order.unitType)} ×{order.count}（{formatG(order.cost)}）
                  </Text>
                  <Text size="xs" c="dimmed">
                    {[
                      `施設 ${order.sites.join("、")}`,
                      ...order.purposes.map((purpose) => `${purpose}のため`),
                    ].join("・")}
                  </Text>
                </div>
              </Group>
            </li>
          ))}
        </ul>
      )}
      <Text size="xs">残る資金 {formatG(left)}</Text>
      {saving && (
        <Text size="xs">
          うち {formatG(saving.amount)} は、次の手番に残しておくのがおすすめです
          {saving.unit_types.length > 0 &&
            `（${saving.unit_types.map(unitName).join("、")}を買うため）`}
        </Text>
      )}
      {later.status === "planned" &&
        later.value.map((purchase) => (
          <Text size="xs" key={`${purchase.turns_ahead}-${purchase.label}`}>
            {purchase.turns_ahead} 手番後の目安: {unitName(purchase.unit_type)}（
            {formatG(purchase.cost)}）
          </Text>
        ))}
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
        const defenses = defensesOf(strategy);
        const estimated = production.status === "planned" && production.value.basis === "estimate";
        return (
          <Stack gap="md">
            {analysis && <Standing analysis={analysis} />}
            <Regions regions={strategy.regions ?? []} />
            {victory.status === "planned" && (
              <Section title="勝ち方">
                <Victory victory={victory.value} />
              </Section>
            )}
            <LayerToggles />
            <Section title="取りたい拠点">
              {captures.length + strategy.other_captures.length === 0 ? (
                <Text size="sm" c="dimmed">
                  今は、すぐに取りに行ける拠点はありません。
                </Text>
              ) : (
                <Captures
                  targets={[...captures, ...strategy.other_captures]}
                  numbered={captures.length}
                  board={board}
                />
              )}
            </Section>
            <Section title="守りたい拠点">
              {defenses.length === 0 ? (
                <Text size="sm" c="dimmed">
                  今のところ、敵に取られそうな拠点はありません。
                </Text>
              ) : (
                <ul className={list} aria-label="守りたい拠点">
                  {defenses.map((target) => (
                    <DefenseRow key={formatCell(target.at)} target={target} board={board} />
                  ))}
                </ul>
              )}
              {holdLine.status === "planned" && holdLine.value.needed.length > 0 && (
                <Text size="xs">
                  {holdLine.value.needed.map(formatCell).join("、")}{" "}
                  を空けると、次の敵の手番に敵が入ってきます。
                </Text>
              )}
            </Section>
            {production.status === "planned" && (
              <Section
                title={`この手番に作るとよい部隊${estimated ? "（部隊を動かすと変わります）" : ""}`}
              >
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
