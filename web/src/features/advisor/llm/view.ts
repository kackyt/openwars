/**
 * @file view.ts
 * @description エンジンの答えを、LLM に送る形に縮めます。
 */
import { TERRAIN_MAP } from "../../../constants/mappings";
import type { UnitData } from "../../../types/game";
import { unitName } from "../labels";
import type { BoardView } from "../overlay/model";
import type { BoardAnalysis, Candidate, DetailReason, Strategy } from "../types";

/** 採点の内訳は先頭の手と比べた長所・短所に置き換える。片方だけにある項目は他方を 0 とする。 */
const detailForLlm = ({ decided_by, options, need }: DetailReason) => {
  const first = new Map(options[0]?.parts.map(({ name, value }) => [name, value]));
  return {
    need,
    decided_by: decided_by.kind === "key" ? { kind: "key", name: decided_by.name } : decided_by,
    // 場面集の「僅差」と同じく、先頭の評価の絶対値に対して 3% 以内。
    close:
      decided_by.kind === "key" &&
      decided_by.name === "総合点" &&
      Math.abs(decided_by.chosen - decided_by.runner_up) <= Math.abs(decided_by.chosen) * 0.03,
    options: options.map(({ keys, parts, ...option }) => {
      const other = new Map(parts.map(({ name, value }) => [name, value]));
      const names = [...new Set([...first.keys(), ...other.keys()])];
      const difference = (name: string) => (other.get(name) ?? 0) - (first.get(name) ?? 0);
      return {
        ...option,
        keys: keys.filter((key) => key.text != null).map(({ name, text }) => ({ name, text })),
        better_than_first: names.filter((name) => difference(name) > 0),
        worse_than_first: names.filter((name) => difference(name) < 0),
      };
    }),
  };
};

/** detail_summary にも内部の評価値が含まれるので、決め手は構造化された情報から渡す。 */
export const candidateForLlm = ({ score: _, reason, ...candidate }: Candidate) => {
  if (!reason) return { ...candidate, reason };
  const { score, detail_summary, detail, ...rest } = reason;
  return { ...candidate, reason: { ...rest, detail: detail && detailForLlm(detail) } };
};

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
}

/**
 * 盤面分析。マスごとの危険は量が多く、マップで見せるので除きます。
 * 代わりに全部隊と全拠点を添えます。「戦車で歩兵を攻撃したら？」のような文を手に直すのに、
 * 危険のない部隊の ID も要るためです。
 */
export const analysisForLlm = (
  {
    threat_cells: _,
    v4_score,
    retreats = [],
    new_losses_after_retreats = [],
    ...analysis
  }: BoardAnalysis,
  board: BoardView,
  { turn, funds, production }: Situation,
) => {
  const losses = analysis.unit_threats.filter((threat) => threat.predicted_loss);
  const sideOf = (faction: string) => {
    if (faction === "neutral") return "neutral";
    return faction === board.faction ? "own" : "enemy";
  };
  return {
    turn,
    funds,
    production,
    predicted_losses: losses.length,
    retreats,
    new_losses_after_retreats,
    // 攻撃元を倒せる手と、その敵が狙える味方を対応付ける。救出の成否は未計算。
    attacks_on_threats: analysis.kills.flatMap(({ move, label, kill }) => {
      if (move.kind !== "attack") return [];
      const threatened = losses.filter((t) => t.attackers.includes(move.target)).map((t) => t.unit);
      return threatened.length ? [{ label, kill, move, threatened }] : [];
    }),
    ...analysis,
    standing: ["自軍優勢", "互角", "敵軍優勢"][1 - Math.sign(v4_score.total_score)],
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
      // 降車の手を比べるには、一覧に出ない積み荷の ID が要る
      ...(unit.faction === board.faction && unit.cargo?.length
        ? { cargo: unit.cargo.map(({ id, type }) => ({ id, type, name: unitName(type) })) }
        : {}),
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
export const strategyForLlm = ({ routes, regions, ...strategy }: Strategy) => ({
  routes: routes ?? [],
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
