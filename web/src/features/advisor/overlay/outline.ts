/**
 * @file outline.ts
 * @description マスの集まりを囲む線。
 */
import { TILE_SIZE } from "../../../constants/rendering";
import { gridToGlobal, type Point, type Topology } from "../../../utils/camera";
import type { Cell } from "../types";

const MAP_ORIGIN = { x: 0, y: 0, scale: 1 };

/** セルの左上の、等倍のマップでの位置 */
export const cellCorner = (cell: Cell, topology: Topology): Point =>
  gridToGlobal(cell.x, cell.y, MAP_ORIGIN, topology);

export interface Segment {
  from: Point;
  to: Point;
}

/**
 * マスの集まりの外周を、等倍のマップの座標で求めます。
 * ヘックスでは上下の行が半マスずれるので、上下の辺は左右の半分ずつに分けて、隣があるかを見ます。
 */
export const outlineSegments = (cells: Cell[], topology: Topology): Segment[] => {
  const inside = new Set(cells.map(({ x, y }) => `${x},${y}`));
  const has = (x: number, y: number) => inside.has(`${x},${y}`);
  const half = TILE_SIZE / 2;

  return cells.flatMap(({ x, y }) => {
    const { x: left, y: top } = cellCorner({ x, y }, topology);
    const [right, bottom] = [left + TILE_SIZE, top + TILE_SIZE];
    const segments: Segment[] = [];
    if (!has(x - 1, y)) segments.push({ from: { x: left, y: top }, to: { x: left, y: bottom } });
    if (!has(x + 1, y)) segments.push({ from: { x: right, y: top }, to: { x: right, y: bottom } });
    for (const [row, edge] of [
      [y - 1, top],
      [y + 1, bottom],
    ]) {
      const line = (from: number, to: number) =>
        segments.push({ from: { x: from, y: edge }, to: { x: to, y: edge } });
      if (topology === "square") {
        if (!has(x, row)) line(left, right);
        continue;
      }
      // 奇数行は半マス右にあるので、左半分に接するのは同じ番号、右半分は次の番号のマス
      const shift = y % 2 === 0 ? -1 : 0;
      if (!has(x + shift, row)) line(left, left + half);
      if (!has(x + shift + 1, row)) line(left + half, right);
    }
    return segments;
  });
};
