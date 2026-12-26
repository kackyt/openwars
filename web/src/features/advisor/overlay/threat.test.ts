import { describe, expect, it } from "vitest";
import type { UnitData } from "../../../types/game";
import { islandMap, type Scene, smallMap } from "../testing/fixtures";
import type { BoardAnalysis, UnitThreatView } from "../types";
import type { BoardView } from "./model";
import { threatLevel, threatOverlay } from "./threat";

const boardOf = (scene: Scene): BoardView => ({
  units: scene.units,
  properties: scene.properties,
  faction: "green",
});
const board = boardOf(smallMap);
const { analysis } = smallMap;
const key = ({ x, y }: { x: number; y: number }) => `${x},${y}`;

describe("threatLevel", () => {
  it.each([
    [1, 1],
    [2, 2],
    [3, 2],
    [4, 3],
    [9, 3],
  ])("敵 %i 部隊は、段階 %i", (attackers, level) => {
    expect(threatLevel(attackers)).toBe(level);
  });
});

describe("threatOverlay", () => {
  it("輪郭では、上の段階の範囲が、下の段階の範囲の内側にある", () => {
    const { areas } = threatOverlay(analysis, null, "outline", board);
    expect(areas.map(({ level }) => level)).toEqual([1, 2, 3]);
    const sets = areas.map(({ cells }) => new Set(cells.map(key)));
    expect(sets[0].size).toBe(analysis.threat_cells.length);
    for (const inner of sets[2]) expect(sets[1].has(inner)).toBe(true);
    for (const inner of sets[1]) expect(sets[0].has(inner)).toBe(true);
  });

  it("塗りつぶしでは、同じマスを 2 度塗らない", () => {
    const { areas } = threatOverlay(analysis, null, "fill", board);
    const cells = areas.flatMap((area) => area.cells.map(key));
    expect(cells).toHaveLength(analysis.threat_cells.length);
    expect(new Set(cells).size).toBe(cells.length);
  });

  it("攻撃が届く部隊に「!」を付け、倒されそうな部隊は色を変える", () => {
    const { badges } = threatOverlay(analysis, null, "outline", board);
    for (const { at, predicted_loss } of analysis.unit_threats) {
      expect(badges).toContainEqual({
        cell: at,
        text: "!",
        shape: "circle",
        tone: predicted_loss ? "danger" : "caution",
      });
    }
  });

  it("占領されそうな拠点に、盾と手番数を付ける", () => {
    const threatened: BoardAnalysis = {
      ...analysis,
      property_threats: [
        { at: { x: 4, y: 7 }, terrain: "都市", by: smallMap.units[0].id, turns: 2 },
      ],
    };
    const { badges } = threatOverlay(threatened, null, "outline", board);
    expect(badges).toContainEqual({
      cell: { x: 4, y: 7 },
      text: "2",
      shape: "shield",
      tone: "shield",
    });
  });

  it("部隊を選ぶと、狙ってくる敵からの線を出し、ほかの部隊を暗くする", () => {
    const threat = analysis.unit_threats.find(
      ({ attackers }) => attackers.length > 0,
    ) as UnitThreatView;
    const target = { kind: "unit", id: threat.unit } as const;
    const overlay = threatOverlay(analysis, target, "outline", board);
    expect(overlay.arrows).toHaveLength(threat.attackers.length);
    for (const { to } of overlay.arrows) expect(to).toEqual(threat.at);
    expect(overlay.litUnits).toEqual([threat.unit, ...threat.attackers]);
    expect(overlay.labels[0].text).toBe(
      threat.attackers_to_kill === null
        ? "1 手番では倒されにくい"
        : `敵 ${threat.attackers_to_kill} 部隊で倒される`,
    );
  });

  it("占領されそうな拠点に触れると、占領しに来る敵からの線を出す", () => {
    const enemy = smallMap.units.find(({ faction }) => faction === "blue") as UnitData;
    const at = { x: 4, y: 7 };
    const threatened: BoardAnalysis = {
      ...analysis,
      property_threats: [{ at, terrain: "都市", by: enemy.id, turns: 2 }],
    };
    const { arrows, boxes } = threatOverlay(threatened, { kind: "defense", at }, "outline", board);
    expect(arrows).toEqual([
      { from: { x: enemy.x, y: enemy.y }, to: at, tone: "danger", head: true },
    ]);
    expect(boxes).toContainEqual({ cell: at, tone: "shield", dashed: true, strong: true });
  });

  it("選んでいなければ、線を出さず、部隊を暗くしない", () => {
    const overlay = threatOverlay(analysis, null, "outline", board);
    expect(overlay.arrows).toEqual([]);
    expect(overlay.litUnits).toBeNull();
  });

  it("危険がない盤面でも描ける", () => {
    const calm: BoardAnalysis = {
      ...islandMap.analysis,
      threat_cells: [],
      unit_threats: [],
      property_threats: [],
    };
    const overlay = threatOverlay(calm, null, "outline", boardOf(islandMap));
    expect(overlay.areas).toEqual([]);
    expect(overlay.badges).toEqual([]);
  });
});
