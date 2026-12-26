import { describe, expect, it } from "vitest";
import type { Topology } from "../../../utils/camera";
import type { Cell } from "../types";
import { outlineSegments } from "./outline";

const lengthOf = (cells: Cell[], topology: Topology) =>
  outlineSegments(cells, topology).reduce(
    (sum, { from, to }) => sum + Math.hypot(to.x - from.x, to.y - from.y),
    0,
  );

describe("outlineSegments", () => {
  it("スクエアの 1 マスは、4 辺で囲む", () => {
    expect(outlineSegments([{ x: 1, y: 1 }], "square")).toHaveLength(4);
    expect(lengthOf([{ x: 1, y: 1 }], "square")).toBe(4 * 48);
  });

  it("ヘックスの 1 マスは、上下の辺を半分ずつに分けて囲む", () => {
    for (const y of [2, 3]) {
      expect(outlineSegments([{ x: 1, y }], "hex")).toHaveLength(6);
      expect(lengthOf([{ x: 1, y }], "hex")).toBe(4 * 48);
    }
  });

  it("ヘックスの奇数行は、半マス右にずらす", () => {
    const xs = outlineSegments([{ x: 0, y: 1 }], "hex").flatMap(({ from, to }) => [from.x, to.x]);
    expect(Math.min(...xs)).toBe(24);
    expect(Math.max(...xs)).toBe(72);
  });

  it("スクエアで、隣り合うマスの間の辺は出ない", () => {
    const pair = [
      { x: 1, y: 1 },
      { x: 2, y: 1 },
    ];
    const column = [
      { x: 1, y: 1 },
      { x: 1, y: 2 },
    ];
    expect(lengthOf(pair, "square")).toBe(6 * 48);
    expect(lengthOf(column, "square")).toBe(6 * 48);
  });

  // 半マスずれて接するので、2 マスの外周は 8 辺から、接する半辺 2 つ分を引いた 7 辺になる
  it.each([
    ["偶数行の左上", { x: 2, y: 2 }, { x: 1, y: 1 }],
    ["偶数行の右上", { x: 2, y: 2 }, { x: 2, y: 1 }],
    ["奇数行の左上", { x: 2, y: 3 }, { x: 2, y: 2 }],
    ["奇数行の右上", { x: 2, y: 3 }, { x: 3, y: 2 }],
    ["奇数行の右下", { x: 2, y: 3 }, { x: 3, y: 4 }],
  ])("ヘックスで、%sに接するマスとの間の辺は出ない", (_, cell, neighbor) => {
    expect(lengthOf([cell, neighbor], "hex")).toBe(7 * 48);
  });

  it("ヘックスで、接していないマスはそれぞれ囲む", () => {
    const apart = [
      { x: 2, y: 2 },
      { x: 3, y: 1 },
    ];
    expect(lengthOf(apart, "hex")).toBe(8 * 48);
  });

  it("囲むマスがなければ、線もない", () => {
    expect(outlineSegments([], "hex")).toEqual([]);
  });
});
