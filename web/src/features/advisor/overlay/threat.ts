/**
 * @file threat.ts
 * @description 次の敵手番の危険をマップに示す印。
 */
import { sameCell } from "../moves";
import type { AdvisorTarget } from "../store/advisorStore";
import type { BoardAnalysis, Cell, UnitThreatView } from "../types";
import { type BoardView, EMPTY_OVERLAY, type OverlayModel, type Tone, unitCell } from "./model";

const DIM = 0.22;

/** 攻撃が届く範囲の見せ方 */
export type ThreatStyle = "outline" | "fill";

/** 届く敵の数の段階。1、2〜3、4 部隊以上 */
export const threatLevel = (attackers: number): 1 | 2 | 3 => {
  if (attackers >= 4) return 3;
  return attackers >= 2 ? 2 : 1;
};

const LEVELS = [1, 2, 3] as const;

export const threatOverlay = (
  analysis: BoardAnalysis,
  shown: AdvisorTarget | null,
  style: ThreatStyle,
  board: BoardView,
): OverlayModel => {
  const areas = LEVELS.map((level) => ({
    level,
    style,
    cells: analysis.threat_cells
      // 輪郭は、その段階以上の範囲を囲む。塗りつぶしは、重ね塗りしないように段階ごとに分ける
      .filter(({ attackers }) =>
        style === "outline" ? threatLevel(attackers) >= level : threatLevel(attackers) === level,
      )
      .map(({ x, y }) => ({ x, y })),
  })).filter(({ cells }) => cells.length > 0);

  const chosen = analysis.unit_threats.find(
    ({ unit }) => shown?.kind === "unit" && unit === shown.id,
  );
  const property = analysis.property_threats.find(
    ({ at }) => shown?.kind === "defense" && sameCell(at, shown.at),
  );
  /** 盤面にいる部隊 `id` から `to` への線 */
  const lineFrom = (id: string, to: Cell, tone: Tone): OverlayModel["arrows"] => {
    const from = unitCell(board, id);
    return from ? [{ from, to, tone, head: true }] : [];
  };
  const toneOf = (threat: UnitThreatView): Tone => (threat.predicted_loss ? "danger" : "caution");

  return {
    ...EMPTY_OVERLAY,
    dim: DIM,
    areas,
    litUnits: chosen ? [chosen.unit, ...chosen.attackers] : null,
    boxes: [
      ...analysis.unit_threats.map((threat) => ({
        cell: threat.at,
        tone: toneOf(threat),
        strong: threat === chosen,
      })),
      ...(property
        ? [{ cell: property.at, tone: "shield" as const, dashed: true, strong: true }]
        : []),
    ],
    badges: [
      ...analysis.unit_threats.map((threat) => ({
        cell: threat.at,
        text: "!",
        shape: "circle" as const,
        tone: toneOf(threat),
      })),
      ...analysis.property_threats.map(({ at, turns }) => ({
        cell: at,
        text: String(turns),
        shape: "shield" as const,
        tone: "shield" as const,
      })),
    ],
    arrows: [
      ...(chosen ? chosen.attackers.flatMap((id) => lineFrom(id, chosen.at, toneOf(chosen))) : []),
      ...(property ? lineFrom(property.by, property.at, "danger") : []),
    ],
    labels: chosen
      ? [
          {
            cell: chosen.at,
            text:
              chosen.attackers_to_kill === null
                ? "1 手番では倒されにくい"
                : `敵 ${chosen.attackers_to_kill} 部隊で倒される`,
            tone: chosen.predicted_loss ? "enemy" : "caution",
            place: "below",
          },
        ]
      : [],
  };
};
