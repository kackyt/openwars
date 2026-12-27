/**
 * @file fixtures.ts
 * @description テストで使う、実際のエンジンの答え（scripts/advisor_fixtures.mjs で書き出したもの）。
 */
import type { PropertyData, TurnInfo, UnitData } from "../../../types/game";
import type { Topology } from "../../../utils/camera";
import type { BoardAnalysis, Candidate, ComparedMove, DefenseTarget, Strategy } from "../types";
import map1 from "./map1.json";
import map3 from "./map3.json";

export interface Scene {
  topology: Topology;
  turnInfo: TurnInfo;
  map: string[][];
  units: UnitData[];
  properties: PropertyData[];
  candidates: Candidate[];
  analysis: BoardAnalysis;
  strategy: Strategy;
  comparison: ComparedMove[];
}

/** 小規模マップの 5 ターン目 */
export const smallMap = map1 as unknown as Scene;
/** 島マップの 7 ターン目 */
export const islandMap = map3 as unknown as Scene;

/** 敵が次に取りに来る自軍の拠点。盤面によっては 1 つもないので、テストではこれを使う */
export const threatenedBy = (scene: Scene, turns: number): DefenseTarget => {
  const home = scene.properties.find(({ owner }) => owner === "green");
  const enemy = scene.units.find(({ faction }) => faction === "blue");
  if (!home || !enemy) throw new Error("自軍の拠点か敵がいない");
  return {
    at: { x: home.x, y: home.y },
    terrain: "都市",
    operation: null,
    reasons: [
      "部隊を作れる施設が 5 から 4 に減ります",
      "収入が 1,000G 減り、敵の収入が 1,000G 増えます",
    ],
    units: [],
    enemy: { turns, unit: enemy.id },
    attackers: 2,
    income: 1000,
    production_site: true,
  };
};
