/**
 * @file strategy.ts
 * @description 戦略（攻める、危ない部隊、取る、守る、作る）をマップに示す印。
 */
import { sameCell } from "../moves";
import type { AdvisorTarget } from "../store/advisorStore";
import type { AssignedUnit, BoardAnalysis, CaptureTime, Cell, Planned, Strategy } from "../types";
import { type BoardView, EMPTY_OVERLAY, mergeOverlays, type OverlayModel, unitCell } from "./model";
import { threatOverlay } from "./threat";

const DIM = 0.3;
const BASE_FILL = 0.28;

/** マップに出す種類 */
export interface StrategyLayers {
  attack: boolean;
  threat: boolean;
  take: boolean;
  hold: boolean;
  make: boolean;
}

export const ALL_LAYERS: StrategyLayers = {
  attack: true,
  threat: true,
  take: true,
  hold: true,
  make: true,
};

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
  const targets = listOf(strategy.defenses);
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
      text: String(enemy.turns),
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

/**
 * 攻める場所。選ばなくても分かるように、狙う敵を最初から囲む。攻撃が届く敵がいなければ、
 * 次に向かう拠点を示す。部隊からの矢印は、数が多くて見づらいので出さない。
 */
const attackOverlay = ({ attack }: Strategy): OverlayModel => {
  if (attack.status === "done" || !attack.value) return EMPTY_OVERLAY;
  const strike = attack.status === "strike";
  const cells = strike ? attack.value.targets.map(({ at }) => at) : [attack.value.at];
  return {
    ...EMPTY_OVERLAY,
    boxes: cells.map((cell) => ({ cell, tone: "danger", fill: BASE_FILL, strong: true })),
    badges: [
      { cell: attack.value.at, text: strike ? "攻" : "次", shape: "circle", tone: "danger" },
    ],
  };
};

export const strategyOverlay = (
  strategy: Strategy,
  /** 危ない部隊の元になる盤面分析。まだ届いていなければ null */
  analysis: BoardAnalysis | null,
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
  // 選んだ部隊のほかを暗くする指定（litUnits）は、先に置いたものが残る
  const threats = layers.threat && analysis ? threatOverlay(analysis, shown, board) : EMPTY_OVERLAY;
  return [
    layers.take ? takeOverlay(strategy, touched("capture"), board) : EMPTY_OVERLAY,
    layers.hold ? holdOverlay(strategy, touched("defense"), board) : EMPTY_OVERLAY,
    layers.make ? makeOverlay(strategy, board) : EMPTY_OVERLAY,
    layers.attack ? attackOverlay(strategy) : EMPTY_OVERLAY,
  ].reduce(mergeOverlays, { ...threats, dim: DIM });
};
