/**
 * @file camera.ts
 * @description 画面とマップの位置の変換、拡大縮小、スクロールの限界を計算する純粋関数。
 */

import {
  CAMERA_FIT_MARGIN,
  CAMERA_FOCUS_INSET,
  CAMERA_FOCUS_MAX_SCALE,
  CAMERA_MAX_SCALE,
  CAMERA_PADDING_BOTTOM,
  CAMERA_PADDING_LEFT,
  CAMERA_PADDING_RIGHT,
  CAMERA_PADDING_TOP,
  PINCH_ZOOM_LIMIT,
  PINCH_ZOOM_SPEED,
  POPUP_MENU_MIN_MARGIN,
  TILE_SIZE,
  WHEEL_ZOOM_SPEED,
} from "../constants/rendering";

/** グリッド形式 */
export type Topology = "square" | "hex";

export interface Point {
  x: number;
  y: number;
}

/** グリッドのセル座標 */
export type Cell = Point;

export interface Size {
  width: number;
  height: number;
}

/** マップの見え方。画面の位置 = 等倍のマップの位置 × scale + (x, y) */
export interface Camera {
  x: number;
  y: number;
  scale: number;
}

/** ホイールの 1 行と 1 ページを px に直す係数。添字は WheelEvent.deltaMode */
const WHEEL_DELTA_UNITS = [1, 16, 400];

const clamp = (value: number, low: number, high: number) => Math.max(low, Math.min(high, value));

/** ヘックスの奇数行は、半マス右にずれる */
const rowOffset = (gridY: number, topology: Topology) =>
  topology === "hex" && gridY % 2 !== 0 ? TILE_SIZE / 2 : 0;

/** マップ全体の、等倍での大きさ (px) を求めます。 */
export const mapPixelSize = (columns: number, rows: number, topology: Topology): Size => ({
  width: columns * TILE_SIZE + (topology === "hex" ? TILE_SIZE / 2 : 0),
  height: rows * TILE_SIZE,
});

/** 画面上の位置 (px) を、グリッドのセル座標に変換します。 */
export const globalToGrid = (
  point: Point,
  camera: Camera,
  topology: Topology,
): { gridX: number; gridY: number } => {
  const localX = (point.x - camera.x) / camera.scale;
  const localY = (point.y - camera.y) / camera.scale;
  const gridY = Math.floor(localY / TILE_SIZE);
  const gridX = Math.floor((localX - rowOffset(gridY, topology)) / TILE_SIZE);
  return { gridX, gridY };
};

/** セルの左上の、画面上の位置 (px) を求めます。 */
export const gridToGlobal = (
  gridX: number,
  gridY: number,
  camera: Camera,
  topology: Topology,
): Point => ({
  x: (gridX * TILE_SIZE + rowOffset(gridY, topology)) * camera.scale + camera.x,
  y: gridY * TILE_SIZE * camera.scale + camera.y,
});

/** マップ全体が、端の余白を除いた画面に収まる最大の倍率を求めます。 */
export const fitScale = (map: Size, viewport: Size): number => {
  // マップを読み込む前や、画面が余白より狭いときも、0 や負の倍率にしない
  const ratio = (view: number, size: number) =>
    size > 0 ? Math.max(1, view - 2 * CAMERA_FIT_MARGIN) / size : CAMERA_MAX_SCALE;
  return Math.min(
    CAMERA_MAX_SCALE,
    ratio(viewport.width, map.width),
    ratio(viewport.height, map.height),
  );
};

/** 倍率の下限。等倍で全体が入るマップは、等倍より小さくしません。 */
export const minScale = (map: Size, viewport: Size): number => Math.min(1, fitScale(map, viewport));

const clampScale = (scale: number, map: Size, viewport: Size) =>
  clamp(scale, minScale(map, viewport), CAMERA_MAX_SCALE);

/** `from` の下にあるマップの点が `to` に来るように、倍率を変えたカメラを求めます。 */
const rescale = (camera: Camera, from: Point, to: Point, scale: number): Camera => ({
  x: to.x - ((from.x - camera.x) / camera.scale) * scale,
  y: to.y - ((from.y - camera.y) / camera.scale) * scale,
  scale,
});

/**
 * カメラを、倍率とスクロールの限界に収めます。
 * UI パネルに隠れた端のマスも操作できるように、上下左右に余白を持たせます。
 */
export const clampCamera = (camera: Camera, map: Size, viewport: Size): Camera => {
  const center = { x: viewport.width / 2, y: viewport.height / 2 };
  const scale = clampScale(camera.scale, map, viewport);
  const { x, y } = scale === camera.scale ? camera : rescale(camera, center, center, scale);
  // マップが画面より大きければ両端の余白まで動かせ、小さければ余白の内側で自由に動かせる
  const clampAxis = (value: number, start: number, end: number) =>
    clamp(value, Math.min(start, end), Math.max(start, end));
  return {
    x: clampAxis(x, CAMERA_PADDING_LEFT, viewport.width - map.width * scale - CAMERA_PADDING_RIGHT),
    y: clampAxis(
      y,
      CAMERA_PADDING_TOP,
      viewport.height - map.height * scale - CAMERA_PADDING_BOTTOM,
    ),
    scale,
  };
};

/** 画面の `point` を中心に、倍率を `scale` へ変えます。 */
export const zoomAt = (
  camera: Camera,
  point: Point,
  scale: number,
  map: Size,
  viewport: Size,
): Camera =>
  clampCamera(rescale(camera, point, point, clampScale(scale, map, viewport)), map, viewport);

/** マップ全体を、画面の中央に収めます。 */
export const fitAll = (map: Size, viewport: Size): Camera => {
  const scale = fitScale(map, viewport);
  return clampCamera(
    {
      x: (viewport.width - map.width * scale) / 2,
      y: (viewport.height - map.height * scale) / 2,
      scale,
    },
    map,
    viewport,
  );
};

/**
 * 決まったマスを見せるのに使う、上下の範囲。
 * 右上と左下のパネルを避けます。低い画面では、上のパネルだけを、できる範囲で避けます。
 */
const focusBand = ({ height }: Size): { top: number; bottom: number } =>
  height >= 4 * CAMERA_FOCUS_INSET
    ? { top: CAMERA_FOCUS_INSET, bottom: height - CAMERA_FOCUS_INSET }
    : { top: Math.min(CAMERA_FOCUS_INSET, height * 0.4), bottom: height };

/** 渡したセルがすべて画面に入り、中央に来るカメラを求めます。`maxScale` より大きくはしません。 */
export const focusOn = (
  cells: Cell[],
  topology: Topology,
  map: Size,
  viewport: Size,
  maxScale: number = CAMERA_FOCUS_MAX_SCALE,
): Camera => {
  const corners = cells.map(({ x, y }) => gridToGlobal(x, y, { x: 0, y: 0, scale: 1 }, topology));
  const left = Math.min(...corners.map(({ x }) => x));
  const top = Math.min(...corners.map(({ y }) => y));
  const width = Math.max(...corners.map(({ x }) => x)) + TILE_SIZE - left;
  const height = Math.max(...corners.map(({ y }) => y)) + TILE_SIZE - top;
  const band = focusBand(viewport);
  // 端のセルが画面の縁に付かないように、周りに 1 マス分の余白を取る
  const scale = clampScale(
    Math.min(maxScale, viewport.width / (width + 2 * TILE_SIZE), (band.bottom - band.top) / height),
    map,
    viewport,
  );
  return clampCamera(
    {
      x: viewport.width / 2 - (left + width / 2) * scale,
      y: (band.top + band.bottom) / 2 - (top + height / 2) * scale,
      scale,
    },
    map,
    viewport,
  );
};

/** セル全体が、パネルを避けた画面に入っているか。 */
export const isCellVisible = (
  cell: Cell,
  camera: Camera,
  topology: Topology,
  viewport: Size,
): boolean => {
  const corner = gridToGlobal(cell.x, cell.y, camera, topology);
  const size = TILE_SIZE * camera.scale;
  const band = focusBand(viewport);
  return (
    corner.x >= 0 &&
    corner.x + size <= viewport.width &&
    corner.y >= band.top &&
    corner.y + size <= band.bottom
  );
};

/** 2 本の指の動きに合わせて、つまんだ所が指に付いてくるように拡大縮小と移動をします。 */
export const pinch = (
  camera: Camera,
  before: [Point, Point],
  after: [Point, Point],
  map: Size,
  viewport: Size,
): Camera => {
  const distance = ([a, b]: [Point, Point]) => Math.hypot(a.x - b.x, a.y - b.y);
  const middle = ([a, b]: [Point, Point]) => ({ x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 });
  const [from, to] = [distance(before), distance(after)];
  // 指が重なっている間は、間隔の比が決まらないので倍率を変えない
  const factor = from > 0 && to > 0 ? to / from : 1;
  const scale = clampScale(camera.scale * factor, map, viewport);
  return clampCamera(rescale(camera, middle(before), middle(after), scale), map, viewport);
};

/**
 * ホイールの回転量を、倍率に掛ける係数に変えます。奥へ回すと 1 より大きくなります。
 * トラックパッドのピンチは、ブラウザが ctrlKey 付きの wheel にして届けます（`isPinch`）。
 */
export const wheelFactor = (deltaY: number, deltaMode: number, isPinch = false): number => {
  const distance = -deltaY * (WHEEL_DELTA_UNITS[deltaMode] ?? 1);
  return Math.exp(
    isPinch
      ? clamp(distance * PINCH_ZOOM_SPEED, -PINCH_ZOOM_LIMIT, PINCH_ZOOM_LIMIT)
      : distance * WHEEL_ZOOM_SPEED,
  );
};

/** セルに対する、大きさ `menu` のメニューの表示位置 (px) を、画面からはみ出さないように求めます。 */
export const menuPosition = (
  gridX: number,
  gridY: number,
  camera: Camera,
  topology: Topology,
  viewport: Size,
  menu: Size,
): { screenX: number; screenY: number } => {
  const cell = gridToGlobal(gridX, gridY, camera, topology);
  const inScreen = (value: number, screen: number, size: number) =>
    clamp(value, POPUP_MENU_MIN_MARGIN, Math.max(POPUP_MENU_MIN_MARGIN, screen - size));
  return {
    screenX: inScreen(cell.x + (TILE_SIZE * camera.scale) / 2, viewport.width, menu.width),
    screenY: inScreen(cell.y, viewport.height, menu.height),
  };
};
