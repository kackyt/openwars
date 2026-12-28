/**
 * @file draw.ts
 * @description 印の図形を Pixi の Graphics に描く関数。位置は等倍のマップの座標です。
 */
import type { Graphics } from "pixi.js";
import { TILE_SIZE } from "../../../constants/rendering";
import type { Point, Topology } from "../../../utils/camera";
import type { Cell } from "../types";
import type { BadgeShape, OverlayModel } from "./model";
import { cellCorner, outlineSegments } from "./outline";
import { TONE_COLOR } from "./tone";

const OUTLINE = 0x111111;
const ARROW_WIDTH = 6;
const DOT_RADIUS = 2.5;
const DOT_GAP = 11;
const HEAD_LENGTH = 16;
/** 矢じりの先から、行き先のマスの中央までの間 */
const ARROW_GAP = 14;
/** 矢印の曲がり具合。向かい合う矢印が重ならないように、少し膨らませる */
const CURVE = 0.18;

/** セルの中央の位置 */
export const cellCenter = (cell: Cell, topology: Topology): Point => {
  const corner = cellCorner(cell, topology);
  return { x: corner.x + TILE_SIZE / 2, y: corner.y + TILE_SIZE / 2 };
};

export const drawBoxes = (g: Graphics, boxes: OverlayModel["boxes"], topology: Topology) => {
  for (const { cell, tone, dashed, fill, strong } of boxes) {
    const { x, y } = cellCorner(cell, topology);
    const color = TONE_COLOR[tone];
    const size = TILE_SIZE - 4;
    if (fill) {
      g.roundRect(x + 2, y + 2, size, size, 5).fill({ color, alpha: fill });
    }
    const line = { width: strong ? 4 : 2, color };
    if (!dashed) {
      g.roundRect(x + 2, y + 2, size, size, 5).stroke(line);
      continue;
    }
    // Pixi の線には点線がないので、各辺を 3 つに分けて描く
    const [left, top, right, bottom] = [x + 2, y + 2, x + 2 + size, y + 2 + size];
    const part = size / 5;
    for (const start of [0, 2 * part, 4 * part]) {
      for (const edge of [top, bottom]) {
        g.moveTo(left + start, edge);
        g.lineTo(left + start + part, edge);
      }
      for (const edge of [left, right]) {
        g.moveTo(edge, top + start);
        g.lineTo(edge, top + start + part);
      }
    }
    g.stroke(line);
  }
};

/** 攻撃が届く範囲の、段階ごとの線の色と太さ */
const AREA_LINE = { 1: 0xffd0a8, 2: 0xff9147, 3: 0xff2d1f };
const AREA_WIDTH = { 1: 3, 2: 4, 3: 6 };

export const drawAreas = (g: Graphics, areas: OverlayModel["areas"], topology: Topology) => {
  for (const { level, cells } of areas) {
    const segments = outlineSegments(cells, topology);
    // 図形がないまま線を引くと、直前に描いた図形へ重ねて引かれてしまう
    if (segments.length === 0) continue;
    for (const { from, to } of segments) {
      g.moveTo(from.x, from.y);
      g.lineTo(to.x, to.y);
    }
    g.stroke({ width: AREA_WIDTH[level], color: AREA_LINE[level] });
  }
};

export const drawArrows = (g: Graphics, arrows: OverlayModel["arrows"], topology: Topology) => {
  for (const { from, to, tone, dotted, head } of arrows) {
    const [a, center] = [cellCenter(from, topology), cellCenter(to, topology)];
    const distance = Math.hypot(center.x - a.x, center.y - a.y);
    if (distance === 0) continue;
    // 矢じりが、行き先のマスの部隊や印に隠れないように、中央の手前で止める
    const stop = head ? 1 - ARROW_GAP / distance : 1;
    const b = { x: a.x + (center.x - a.x) * stop, y: a.y + (center.y - a.y) * stop };
    const length = distance * stop;
    const bend = {
      x: (a.x + b.x) / 2 - (b.y - a.y) * CURVE,
      y: (a.y + b.y) / 2 + (b.x - a.x) * CURVE,
    };
    const at = (t: number): Point => ({
      x: (1 - t) ** 2 * a.x + 2 * (1 - t) * t * bend.x + t ** 2 * b.x,
      y: (1 - t) ** 2 * a.y + 2 * (1 - t) * t * bend.y + t ** 2 * b.y,
    });
    const color = TONE_COLOR[tone];

    if (dotted) {
      const count = Math.max(2, Math.floor(length / DOT_GAP));
      for (let i = 1; i < count; i++) {
        const point = at(i / count);
        g.circle(point.x, point.y, DOT_RADIUS)
          .fill({ color, alpha: 0.9 })
          .stroke({ width: 1, color: OUTLINE, alpha: 0.8 });
      }
      continue;
    }

    // 線の先が矢じりからはみ出さないように、少し手前で止める
    const end = head ? Math.max(0.5, 1 - (HEAD_LENGTH * 0.8) / length) : 1;
    const steps = 16;
    for (const [width, stroke] of [
      [ARROW_WIDTH + 4, OUTLINE],
      [ARROW_WIDTH, color],
    ]) {
      g.moveTo(a.x, a.y);
      for (let i = 1; i <= steps; i++) {
        const point = at((end * i) / steps);
        g.lineTo(point.x, point.y);
      }
      g.stroke({ width, color: stroke });
    }
    if (!head) continue;
    const angle = Math.atan2(b.y - bend.y, b.x - bend.x);
    const corner = (offset: number) => [
      b.x - HEAD_LENGTH * Math.cos(angle - offset),
      b.y - HEAD_LENGTH * Math.sin(angle - offset),
    ];
    g.poly([b.x, b.y, ...corner(0.55), ...corner(-0.55)])
      .fill(color)
      .stroke({ width: 2, color: OUTLINE });
  }
};

/** 番号などの印の下地。文字数に合わせて横に伸ばします。 */
export const badgeSize = (text: string) => ({
  width: Math.max(24, 12 + text.length * 9),
  height: 24,
});

export const drawBadges = (g: Graphics, badges: OverlayModel["badges"], topology: Topology) => {
  for (const { cell, text, shape, tone } of badges) {
    const { x, y } = badgeCenter(cell, shape, topology);
    const { width, height } = badgeSize(text);
    if (shape === "shield") {
      const half = 13;
      g.moveTo(x - half, y - 12);
      g.lineTo(x + half, y - 12);
      g.lineTo(x + half, y + 1);
      g.quadraticCurveTo(x + half, y + 11, x, y + 17);
      g.quadraticCurveTo(x - half, y + 11, x - half, y + 1);
      g.closePath();
    } else {
      g.roundRect(x - width / 2, y - height / 2, width, height, height / 2);
    }
    g.fill(TONE_COLOR[tone]).stroke({ width: 2, color: OUTLINE });
  }
};

/**
 * 印の中央。番号はセルの左上、盾は右上、危ない部隊の印は左下に置いて、
 * 同じセルでも重ならないようにします。
 */
export const badgeCenter = (cell: Cell, shape: BadgeShape, topology: Topology): Point => {
  const corner = cellCorner(cell, topology);
  return {
    x: corner.x + (shape === "shield" ? TILE_SIZE - 6 : 6),
    y: corner.y + (shape === "alert" ? TILE_SIZE - 6 : 6),
  };
};
