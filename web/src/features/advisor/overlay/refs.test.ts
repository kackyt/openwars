import { describe, expect, it } from "vitest";
import type { RefSource } from "../llm/reply";
import { smallMap } from "../testing/fixtures";
import { type BoardView, EMPTY_OVERLAY, overlayCells } from "./model";
import { refsOverlay } from "./refs";

const [unit] = smallMap.units;
const [property] = smallMap.properties;
const [candidate] = smallMap.candidates;
const board: BoardView = {
  units: smallMap.units,
  properties: smallMap.properties,
  faction: "green",
};
const moves: RefSource["moves"] = {
  [candidate.move_id]: { ...candidate },
};

describe("refsOverlay", () => {
  it("部隊と拠点を、枠で囲む", () => {
    const at = { x: property.x, y: property.y };
    const overlay = refsOverlay(
      [
        { kind: "unit", id: unit.id },
        { kind: "base", at },
      ],
      moves,
      board,
    );
    expect(overlayCells(overlay)).toEqual([{ x: unit.x, y: unit.y }, at]);
    expect(overlay.litUnits).toEqual([unit.id]);
  });

  it("拠点の枠は、V4 が取る拠点の金や、守る拠点の水色と違う色にする", () => {
    const at = { x: property.x, y: property.y };
    const [box] = refsOverlay([{ kind: "base", at }], moves, board).boxes;
    expect(["gold", "shield"]).not.toContain(box.tone);
  });

  it("手は、矢印と標的で示す", () => {
    const overlay = refsOverlay([{ kind: "move", id: candidate.move_id }], moves, board);
    expect(overlay.boxes.some(({ tone }) => tone === "danger")).toBe(true);
  });

  it("もういない部隊と、知らない手は、何も出さない", () => {
    expect(
      refsOverlay(
        [
          { kind: "unit", id: "いない" },
          { kind: "move", id: "0:0" },
        ],
        {},
        board,
      ),
    ).toEqual({ ...EMPTY_OVERLAY, litUnits: [] });
  });
});
