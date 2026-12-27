/**
 * @file view.ts
 * @description エンジンの答えを、LLM に送る形に縮めます。
 */
import { TERRAIN_MAP } from "../../../constants/mappings";
import type { UnitData } from "../../../types/game";
import { unitName } from "../labels";
import type { BoardView } from "../overlay/model";
import type { BoardAnalysis, Strategy } from "../types";

/** 首都の攻略では勝利予定の手番と同じ値になるので、LLM にも渡さない */
const HIDDEN_KEYS = ["planned_completion_turn"];

/** 答えを、渡さない項目を除いた JSON にします。 */
export const toJson = (value: unknown): string =>
  JSON.stringify(value, (key, inner) => (HIDDEN_KEYS.includes(key) ? undefined : inner));

/** 盤面分析に添える、手番の軍の事情 */
export interface Situation {
  turn: number;
  funds: number;
  /** 作れる施設（sites）ごとの兵種。同じ顔ぶれの施設はまとめる */
  production: { sites: string[]; units: { type: string; name: string; cost: number }[] }[];
  /** 輸送部隊ごとの、乗せている部隊の ID */
  cargo: Record<string, string[]>;
}

/**
 * 盤面分析。マスごとの危険は量が多く、マップで見せるので除きます。
 * 代わりに全部隊と全拠点を添えます。「戦車で歩兵を攻撃したら？」のような文を手に直すのに、
 * 危険のない部隊の ID も要るためです。
 */
export const analysisForLlm = (
  { threat_cells: _, ...analysis }: BoardAnalysis,
  board: BoardView,
  { turn, funds, production, cargo }: Situation,
) => {
  const sideOf = (faction: string) => {
    if (faction === "neutral") return "neutral";
    return faction === board.faction ? "own" : "enemy";
  };
  return {
    turn,
    funds,
    production,
    ...analysis,
    units: board.units.map((unit) => ({
      id: unit.id,
      type: unit.type,
      name: unitName(unit.type),
      side: sideOf(unit.faction),
      x: unit.x,
      y: unit.y,
      hp: unit.hp,
      acted: unit.is_exhausted,
      ...shortages(unit),
      ...(cargo[unit.id] ? { cargo: cargo[unit.id] } : {}),
    })),
    properties: board.properties.map((property) => ({
      name: TERRAIN_MAP[property.type] ?? property.type,
      side: sideOf(property.owner),
      x: property.x,
      y: property.y,
      // 占領の途中の拠点だけ、残りの値を添える
      ...(property.capture_points < property.max_capture_points
        ? { capture_points: property.capture_points }
        : {}),
    })),
  };
};

/** 戦略。地域のマスの一覧は量が多く、マップで見せるので除きます。 */
export const strategyForLlm = ({ regions, ...strategy }: Strategy) => ({
  ...strategy,
  regions: regions?.map(({ cells: _, ...region }) => region),
});

/** 燃料と弾が半分を切った部隊にだけ、残りを添える */
const shortages = ({ fuel, weapons }: UnitData) => {
  const low = weapons.filter(({ ammo, max_ammo }) => ammo * 2 < max_ammo);
  return {
    ...(fuel.current * 2 < fuel.max ? { fuel: `${fuel.current}/${fuel.max}` } : {}),
    ...(low.length > 0
      ? { ammo: low.map(({ name, ammo, max_ammo }) => `${name} ${ammo}/${max_ammo}`) }
      : {}),
  };
};
