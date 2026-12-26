/**
 * @file fixtures.ts
 * @description テストで使う、実際のエンジンの答え（scripts/advisor_fixtures.mjs で書き出したもの）。
 */
import type { PropertyData, TurnInfo, UnitData } from "../../../types/game";
import type { Topology } from "../../../utils/camera";
import type { BoardAnalysis, Candidate, ComparedMove, Strategy } from "../types";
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
