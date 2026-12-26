/**
 * @file moves.ts
 * @description 手の見分けと、手に関わる部隊やマス。
 */
import type { Cell, ProposedMove } from "./types";

/** 手の中身を表す文字列。項目の並びが違っても、同じ手なら同じになる */
export const moveKey = (move: ProposedMove): string => {
  const sorted = (value: unknown): unknown =>
    value && typeof value === "object"
      ? Object.fromEntries(
          Object.entries(value)
            .sort(([a], [b]) => (a < b ? -1 : 1))
            .map(([key, inner]) => [key, sorted(inner)]),
        )
      : value;
  return JSON.stringify(sorted(move));
};

export const sameMove = (a: ProposedMove, b: ProposedMove): boolean => moveKey(a) === moveKey(b);

export const sameCell = (a: Cell, b: Cell): boolean => a.x === b.x && a.y === b.y;
