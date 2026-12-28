import { describe, expect, it } from "vitest";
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
  it("上の段階の範囲が、下の段階の範囲の内側にある", () => {
    const { areas } = threatOverlay(analysis, null, board);
    expect(areas.map(({ level }) => level)).toEqual([1, 2, 3]);
    const sets = areas.map(({ cells }) => new Set(cells.map(key)));
    expect(sets[0].size).toBe(analysis.threat_cells.length);
    for (const inner of sets[2]) expect(sets[1].has(inner)).toBe(true);
    for (const inner of sets[1]) expect(sets[0].has(inner)).toBe(true);
  });

  it("倒されそうな部隊だけに「!」を付け、枠は付けない", () => {
    const { badges, boxes } = threatOverlay(analysis, null, board);
    const lost = analysis.unit_threats.filter(({ predicted_loss }) => predicted_loss);
    expect(lost.length).toBeGreaterThan(0);
    expect(badges).toEqual(
      lost.map(({ at }) => ({ cell: at, text: "!", shape: "alert", tone: "danger" })),
    );
    expect(boxes).toEqual([]);
  });

  it("倒されにくい部隊は、選んだときだけ、色を変えて印と枠を付ける", () => {
    const safe = analysis.unit_threats.find(({ predicted_loss }) => !predicted_loss);
    if (!safe) throw new Error("倒されにくい部隊がいない");
    const { badges, boxes } = threatOverlay(analysis, { kind: "unit", id: safe.unit }, board);
    expect(badges).toContainEqual({ cell: safe.at, text: "!", shape: "alert", tone: "caution" });
    expect(boxes).toEqual([{ cell: safe.at, tone: "caution", strong: true }]);
  });

  it("部隊を選ぶと、狙ってくる敵からの線を出し、ほかの部隊を暗くする", () => {
    const threat = analysis.unit_threats.find(
      ({ attackers }) => attackers.length > 0,
    ) as UnitThreatView;
    const target = { kind: "unit", id: threat.unit } as const;
    const overlay = threatOverlay(analysis, target, board);
    expect(overlay.arrows).toHaveLength(threat.attackers.length);
    for (const { to } of overlay.arrows) expect(to).toEqual(threat.at);
    expect(overlay.litUnits).toEqual([threat.unit, ...threat.attackers]);
    expect(overlay.labels[0].text).toBe(
      threat.attackers_to_kill === null
        ? "1 手番では倒されにくい"
        : `敵 ${threat.attackers_to_kill} 部隊で倒される`,
    );
  });

  it("選んでいなければ、線を出さず、部隊を暗くしない", () => {
    const overlay = threatOverlay(analysis, null, board);
    expect(overlay.arrows).toEqual([]);
    expect(overlay.litUnits).toBeNull();
  });

  it("危険がない盤面でも描ける", () => {
    const calm: BoardAnalysis = {
      ...islandMap.analysis,
      threat_cells: [],
      unit_threats: [],
    };
    const overlay = threatOverlay(calm, null, boardOf(islandMap));
    expect(overlay.areas).toEqual([]);
    expect(overlay.badges).toEqual([]);
  });
});
