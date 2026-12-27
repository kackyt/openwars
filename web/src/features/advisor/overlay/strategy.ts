/**
 * @file strategy.ts
 * @description 戦略（取る、守る、作る、進む）をマップに示す印。
 */
import { TERRAIN_CAPITAL } from "../../../constants/mappings";
import { defensesOf } from "../defenses";
import { sameCell } from "../moves";
import type { AdvisorTarget } from "../store/advisorStore";
import type { AssignedUnit, CaptureTime, Cell, Planned, Strategy } from "../types";
import { type BoardView, EMPTY_OVERLAY, mergeOverlays, type OverlayModel, unitCell } from "./model";

const DIM = 0.3;
const BASE_FILL = 0.28;

/** マップに出す種類 */
export interface StrategyLayers {
  take: boolean;
  hold: boolean;
  make: boolean;
  advance: boolean;
}

export const ALL_LAYERS: StrategyLayers = { take: true, hold: true, make: true, advance: true };

const listOf = <T>(planned: Planned<T[]>): T[] =>
  planned.status === "planned" ? planned.value : [];

/** 担当部隊から拠点への線 */
const linesFrom = (units: AssignedUnit[], at: Cell, board: BoardView): OverlayModel["arrows"] =>
  units.flatMap(({ unit }) => {
    const from = unitCell(board, unit);
    return from && !sameCell(from, at) ? [{ from, to: at, tone: "gold" as const, head: true }] : [];
  });

/** 占領しに来る敵から拠点への線 */
const lineOfEnemy = (
  enemy: CaptureTime | null,
  at: Cell,
  board: BoardView,
): OverlayModel["arrows"] => {
  const from = enemy && unitCell(board, enemy.unit);
  return from && !sameCell(from, at) ? [{ from, to: at, tone: "danger", head: true }] : [];
};

const takeOverlay = (strategy: Strategy, touched: Cell | null, board: BoardView): OverlayModel => {
  const targets = listOf(strategy.captures);
  const hot = targets.find(({ at }) => touched && sameCell(at, touched));
  return {
    ...EMPTY_OVERLAY,
    boxes: targets.map((target) => ({
      cell: target.at,
      tone: "gold",
      fill: BASE_FILL,
      strong: target === hot,
    })),
    badges: targets.map(({ at }, i) => ({
      cell: at,
      text: String(i + 1),
      shape: "circle",
      tone: "gold",
    })),
    arrows: hot ? linesFrom(hot.units, hot.at, board) : [],
  };
};

const holdOverlay = (strategy: Strategy, touched: Cell | null, board: BoardView): OverlayModel => {
  const targets = defensesOf(strategy);
  const hot = targets.find(({ at }) => touched && sameCell(at, touched));
  return {
    ...EMPTY_OVERLAY,
    boxes: targets.map((target) => ({
      cell: target.at,
      tone: "shield",
      dashed: true,
      fill: BASE_FILL,
      strong: target === hot,
    })),
    badges: targets.map(({ at, enemy }) => ({
      cell: at,
      text: enemy ? String(enemy.turns) : "−",
      shape: "shield",
      tone: "shield",
    })),
    arrows: hot ? lineOfEnemy(hot.enemy, hot.at, board) : [],
  };
};

const makeOverlay = (strategy: Strategy, board: BoardView): OverlayModel => {
  if (strategy.production.status !== "planned") return EMPTY_OVERLAY;
  return {
    ...EMPTY_OVERLAY,
    ghosts: strategy.production.value.now.flatMap(({ move }) =>
      move.kind === "produce"
        ? [
            {
              sprite: { unitType: move.unit_type, faction: board.faction },
              cell: move.site,
              bubble: true,
            },
          ]
        : [],
    ),
  };
};

const advanceOverlay = (strategy: Strategy, board: BoardView): OverlayModel => {
  const capital = strategy.victory.status === "planned" ? strategy.victory.value.capital : null;
  if (!capital) return EMPTY_OVERLAY;
  // エンジンは進む道を返さないので、首都どうしを結んで向きだけを示す
  const home = board.properties.find(
    ({ type, owner }) => type === TERRAIN_CAPITAL && owner === board.faction,
  );
  return {
    ...EMPTY_OVERLAY,
    boxes: [{ cell: capital, tone: "danger", strong: true }],
    bands: home ? [{ from: { x: home.x, y: home.y }, to: capital }] : [],
  };
};

/** 順番を付けていない、ほかに取れる拠点。触れたときだけ、違う枠で示す */
const outsidePlan = (strategy: Strategy, shown: AdvisorTarget | null): OverlayModel => {
  if (shown?.kind !== "capture" && shown?.kind !== "defense") return EMPTY_OVERLAY;
  const isTouched = ({ at }: { at: Cell }) => sameCell(at, shown.at);
  if (shown.kind !== "capture" || !strategy.other_captures.some(isTouched)) return EMPTY_OVERLAY;
  return {
    ...EMPTY_OVERLAY,
    boxes: [{ cell: shown.at, tone: "muted", dashed: true, strong: true }],
  };
};

export const strategyOverlay = (
  strategy: Strategy,
  shown: AdvisorTarget | null,
  layers: StrategyLayers,
  board: BoardView,
): OverlayModel => {
  // 他の印を一時的に隠し、半径を推測せず実際の集計範囲だけを強調する。
  if (shown?.kind === "region") {
    const region = strategy.regions?.find(({ at }) => sameCell(at, shown.at));
    if (region)
      return {
        ...EMPTY_OVERLAY,
        dim: DIM,
        boxes: region.cells.map((cell) => ({
          cell,
          tone: "gold",
          fill: BASE_FILL,
          strong: sameCell(cell, region.at),
        })),
      };
  }
  const touched = (kind: "capture" | "defense") => (shown?.kind === kind ? shown.at : null);
  return [
    layers.advance ? advanceOverlay(strategy, board) : EMPTY_OVERLAY,
    layers.take ? takeOverlay(strategy, touched("capture"), board) : EMPTY_OVERLAY,
    layers.hold ? holdOverlay(strategy, touched("defense"), board) : EMPTY_OVERLAY,
    layers.make ? makeOverlay(strategy, board) : EMPTY_OVERLAY,
    outsidePlan(strategy, shown),
  ].reduce(mergeOverlays, { ...EMPTY_OVERLAY, dim: DIM });
};
