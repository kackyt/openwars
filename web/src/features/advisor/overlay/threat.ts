/**
 * @file threat.ts
 * @description 次の敵手番に危ない部隊と、敵の攻撃が届く範囲をマップに示す印。戦略の印に重ねます。
 */
import type { AdvisorTarget } from "../store/advisorStore";
import type { BoardAnalysis } from "../types";
import { type BoardView, EMPTY_OVERLAY, type OverlayModel, type Tone, unitCell } from "./model";

/** 届く敵の数の段階。1、2〜3、4 部隊以上 */
export const threatLevel = (attackers: number): 1 | 2 | 3 => {
  if (attackers >= 4) return 3;
  return attackers >= 2 ? 2 : 1;
};

const LEVELS = [1, 2, 3] as const;

export const threatOverlay = (
  analysis: BoardAnalysis,
  shown: AdvisorTarget | null,
  board: BoardView,
): OverlayModel => {
  // その段階以上の範囲を囲むので、上の段階の線は、下の段階の線の内側に来る
  const areas = LEVELS.map((level) => ({
    level,
    cells: analysis.threat_cells
      .filter(({ attackers }) => threatLevel(attackers) >= level)
      .map(({ x, y }) => ({ x, y })),
  })).filter(({ cells }) => cells.length > 0);

  const chosen = analysis.unit_threats.find(
    ({ unit }) => shown?.kind === "unit" && unit === shown.id,
  );
  const toneOf = ({ predicted_loss }: { predicted_loss: boolean }): Tone =>
    predicted_loss ? "danger" : "caution";
  // 倒されにくい部隊は、輪郭の内側にいることで分かる。選んだときだけ印を付ける
  const marked = analysis.unit_threats.filter(
    (threat) => threat.predicted_loss || threat === chosen,
  );
  const overlay: OverlayModel = {
    ...EMPTY_OVERLAY,
    areas,
    badges: marked.map((threat) => ({
      cell: threat.at,
      text: "!",
      shape: "alert",
      tone: toneOf(threat),
    })),
  };
  if (!chosen) return overlay;

  const tone = toneOf(chosen);
  const needed = chosen.attackers_to_kill;
  return {
    ...overlay,
    litUnits: [chosen.unit, ...chosen.attackers],
    // 赤い枠は攻める場所にも使うので、最初からは囲まず、選んだ部隊だけを囲む
    boxes: [{ cell: chosen.at, tone, strong: true }],
    arrows: chosen.attackers.flatMap((id) => {
      const from = unitCell(board, id);
      return from ? [{ from, to: chosen.at, tone, head: true }] : [];
    }),
    labels: [
      {
        cell: chosen.at,
        text: needed === null ? "1 手番では倒されにくい" : `敵 ${needed} 部隊で倒される`,
        tone: chosen.predicted_loss ? "enemy" : "caution",
        place: "below",
      },
    ],
  };
};
