/**
 * @file view.ts
 * @description エンジンの答えを、LLM に送る形に縮めます。
 */
import { TERRAIN_MAP } from "../../../constants/mappings";
import { unitName } from "../labels";
import type { BoardView } from "../overlay/model";
import type { BoardAnalysis } from "../types";

/** 首都の攻略では勝利予定の手番と同じ値になるので、LLM にも渡さない */
const HIDDEN_KEYS = ["planned_completion_turn"];

/** 答えを、渡さない項目を除いた JSON にします。 */
export const toJson = (value: unknown): string =>
  JSON.stringify(value, (key, inner) => (HIDDEN_KEYS.includes(key) ? undefined : inner));

/**
 * 盤面分析。マスごとの危険は量が多く、マップで見せるので除きます。
 * 代わりに全部隊と全拠点を添えます。「戦車で歩兵を攻撃したら？」のような文を手に直すのに、
 * 危険のない部隊の ID も要るためです。
 */
export const analysisForLlm = (
  { threat_cells: _, ...analysis }: BoardAnalysis,
  board: BoardView,
) => {
  const sideOf = (faction: string) => {
    if (faction === "neutral") return "neutral";
    return faction === board.faction ? "own" : "enemy";
  };
  return {
    ...analysis,
    units: board.units.map((unit) => ({
      id: unit.id,
      name: unitName(unit.type),
      side: sideOf(unit.faction),
      x: unit.x,
      y: unit.y,
      hp: unit.hp,
      acted: unit.is_exhausted,
    })),
    properties: board.properties.map((property) => ({
      name: TERRAIN_MAP[property.type] ?? property.type,
      side: sideOf(property.owner),
      x: property.x,
      y: property.y,
    })),
  };
};
