/**
 * @file model.ts
 * @description 助言がマップに重ねる印のデータ。描き方は AdvisorLayer が決めます。
 */
import type { PropertyData, UnitData } from "../../../types/game";
import { sameCell } from "../moves";
import type { Cell, HpChange } from "../types";

/** 印の色の役割 */
export type Tone = "plain" | "own" | "enemy" | "gold" | "shield" | "danger" | "caution" | "muted";

export interface OverlayModel {
  /** 盤面の暗さ。0 は暗くしない */
  dim: number;
  /** 明るいままにする部隊。null は全部 */
  litUnits: string[] | null;
  boxes: { cell: Cell; tone: Tone; dashed?: boolean; fill?: number; strong?: boolean }[];
  /** 攻撃が届く範囲。level は届く敵の数の段階 */
  areas: { level: 1 | 2 | 3; cells: Cell[]; style: "outline" | "fill" }[];
  /** 進む向きを示す太い帯 */
  bands: { from: Cell; to: Cell }[];
  arrows: { from: Cell; to: Cell; tone: Tone; dotted?: boolean; head?: boolean }[];
  /** 動いた先や、作る部隊の絵。bubble は施設からの吹き出しにする */
  ghosts: { sprite: { unitType: string; faction: string }; cell: Cell; bubble?: boolean }[];
  badges: { cell: Cell; text: string; shape: "circle" | "shield"; tone: Tone }[];
  labels: { cell: Cell; text: string; tone: Tone; place: "above" | "below" }[];
}

export const EMPTY_OVERLAY: OverlayModel = {
  dim: 0,
  litUnits: null,
  boxes: [],
  areas: [],
  bands: [],
  arrows: [],
  ghosts: [],
  badges: [],
  labels: [],
};

/** 印を決めるのに使う、今の盤面 */
export interface BoardView {
  units: UnitData[];
  properties: PropertyData[];
  /** 自軍の勢力 */
  faction: string;
}

/** 部隊のいるマス。盤面にいなければ null */
export const unitCell = (board: BoardView, id: string): Cell | null => {
  const unit = board.units.find((candidate) => candidate.id === id);
  return unit ? { x: unit.x, y: unit.y } : null;
};

/** 両方の印を並べます。返答が欄と同じ手を指すことがあるので、まったく同じ印は 1 つにします。 */
const union = <T>(base: T[], extra: T[]): T[] => {
  if (extra.length === 0) return base;
  const known = new Set(base.map((mark) => JSON.stringify(mark)));
  return [...base, ...extra.filter((mark) => !known.has(JSON.stringify(mark)))];
};

/** `extra` を `base` に重ねます。空の印を重ねても、`base` は変わりません。 */
export const mergeOverlays = (base: OverlayModel, extra: OverlayModel): OverlayModel => ({
  dim: Math.max(base.dim, extra.dim),
  litUnits: base.litUnits && extra.litUnits ? union(base.litUnits, extra.litUnits) : base.litUnits,
  boxes: union(base.boxes, extra.boxes),
  areas: union(base.areas, extra.areas),
  bands: union(base.bands, extra.bands),
  arrows: union(base.arrows, extra.arrows),
  ghosts: union(base.ghosts, extra.ghosts),
  badges: union(base.badges, extra.badges),
  labels: union(base.labels, extra.labels),
});

/** 見せたいマス。攻撃が届く範囲と帯は広いので含めません。 */
export const overlayCells = (overlay: OverlayModel): Cell[] => {
  const cells = [
    ...overlay.boxes.map(({ cell }) => cell),
    ...overlay.arrows.flatMap(({ from, to }) => [from, to]),
    ...overlay.ghosts.map(({ cell }) => cell),
    ...overlay.badges.map(({ cell }) => cell),
    ...overlay.labels.map(({ cell }) => cell),
  ];
  return cells.filter((cell, i) => cells.findIndex((other) => sameCell(cell, other)) === i);
};

/** HP の変化を、ゲーム画面と同じ 10 段階で表したもの */
export interface HpText {
  before: number;
  min: number;
  max: number;
  text: string;
}

export const hpText = (change: HpChange): HpText => {
  const before = change.before.display;
  const min = change.after_min.display;
  const max = change.after_max.display;
  return { before, min, max, text: `${before} → ${min === max ? min : `${min}〜${max}`}` };
};
