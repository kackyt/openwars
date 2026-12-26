import { describe, expect, it } from "vitest";
import { ACTION_MENU_SIZE, PRODUCE_MENU_SIZE } from "../constants/rendering";
import {
  type Camera,
  clampCamera,
  fitAll,
  fitScale,
  globalToGrid,
  gridToGlobal,
  mapPixelSize,
  menuPosition,
  minScale,
  type Point,
  pinch,
  type Size,
  type Topology,
  wheelFactor,
  zoomAt,
} from "./camera";

/** 画面の点の下にある、等倍のマップの点 */
const mapPointUnder = (camera: Camera, point: Point): Point => ({
  x: (point.x - camera.x) / camera.scale,
  y: (point.y - camera.y) / camera.scale,
});

const expectSamePoint = (actual: Point, expected: Point) => {
  expect(actual.x).toBeCloseTo(expected.x);
  expect(actual.y).toBeCloseTo(expected.y);
};

describe("camera utils", () => {
  describe("globalToGrid", () => {
    it("should calculate correct grid coordinates for square topology", () => {
      // 48px タイル、カメラ位置(0,0)、四角形
      const result = globalToGrid({ x: 100, y: 60 }, { x: 0, y: 0, scale: 1 }, "square");
      // 100 / 48 = 2.08 -> 2
      // 60 / 48 = 1.25 -> 1
      expect(result).toEqual({ gridX: 2, gridY: 1 });
    });

    it("should offset gridX for odd rows in hex topology", () => {
      // hexの場合、奇数行（gridY=1）は半マス（24px）右にずれる
      // Y = 60 (gridY = 1), X = 100
      // localX - 24 = 76 -> 76 / 48 = 1.58 -> 1
      const result = globalToGrid({ x: 100, y: 60 }, { x: 0, y: 0, scale: 1 }, "hex");
      expect(result).toEqual({ gridX: 1, gridY: 1 });
    });

    it("should take camera offset into account", () => {
      // カメラが右下に 10px ずつずれている場合
      // X = 100 -> localX = 100 - 10 = 90 -> 90 / 48 = 1.875 -> 1
      // Y = 60 -> localY = 60 - 10 = 50 -> 50 / 48 = 1.04 -> 1
      const result = globalToGrid({ x: 100, y: 60 }, { x: 10, y: 10, scale: 1 }, "square");
      expect(result).toEqual({ gridX: 1, gridY: 1 });
    });

    it.each(
      [0.5, 1, 2].flatMap((scale) =>
        (["square", "hex"] as Topology[]).map((topology) => ({ scale, topology })),
      ),
    )("倍率 $scale の $topology で、マスの四隅の内側が元のマスに戻る", ({ scale, topology }) => {
      const camera = { x: -37, y: 21, scale };
      for (const [gridX, gridY] of [
        [0, 0],
        [3, 1],
        [7, 4],
        [12, 9],
      ]) {
        const corner = gridToGlobal(gridX, gridY, camera, topology);
        for (const [dx, dy] of [
          [1, 1],
          [47, 1],
          [1, 47],
          [47, 47],
        ]) {
          const inside = { x: corner.x + dx * scale, y: corner.y + dy * scale };
          expect(globalToGrid(inside, camera, topology)).toEqual({ gridX, gridY });
        }
      }
    });
  });

  describe("gridToGlobal", () => {
    it("should calculate correct screen coordinates for square topology", () => {
      const result = gridToGlobal(2, 1, { x: -10, y: -20, scale: 1 }, "square");
      // X: 2 * 48 + 0 - 10 = 86
      // Y: 1 * 48 - 20 = 28
      expect(result).toEqual({ x: 86, y: 28 });
    });

    it("should offset globalX for odd rows in hex topology", () => {
      const result = gridToGlobal(2, 1, { x: -10, y: -20, scale: 1 }, "hex");
      // X: 2 * 48 + 24 - 10 = 110
      // Y: 1 * 48 - 20 = 28
      expect(result).toEqual({ x: 110, y: 28 });
    });
  });

  describe("clampCamera", () => {
    it("should clamp camera coordinates within padded boundaries", () => {
      // マップサイズ 480x480、ウィンドウサイズ 640x480
      // PADDING_LEFT=60, PADDING_TOP=120 にクランプされる
      const map = { width: 480, height: 480 };
      const result = clampCamera({ x: 200, y: 200, scale: 1 }, map, { width: 640, height: 480 });
      expect(result).toEqual({ x: 60, y: 120, scale: 1 });
    });

    it("should allow scrolling with padding to expose map edges around UI panels", () => {
      // マップサイズ 960x960, ウィンドウサイズ 640x480
      // minX = 640 - 960 - 120 = -440, maxX = 60
      // minY = 480 - 960 - 140 = -620, maxY = 120
      const map = { width: 960, height: 960 };
      const viewport = { width: 640, height: 480 };
      const clamp = (x: number, y: number) => clampCamera({ x, y, scale: 1 }, map, viewport);
      expect(clamp(-100, -200)).toEqual({ x: -100, y: -200, scale: 1 });
      // 左上の限界値
      expect(clamp(200, 300)).toEqual({ x: 60, y: 120, scale: 1 });
      // 右下の限界値
      expect(clamp(-700, -800)).toEqual({ x: -440, y: -620, scale: 1 });
    });

    it("スクロールの限界は、拡大した後のマップの大きさで決まる", () => {
      // 960 × 2 = 1920。minX = 640 - 1920 - 120 = -1400、minY = 480 - 1920 - 140 = -1580
      const map = { width: 960, height: 960 };
      const viewport = { width: 640, height: 480 };
      expect(clampCamera({ x: -9999, y: -9999, scale: 2 }, map, viewport)).toEqual({
        x: -1400,
        y: -1580,
        scale: 2,
      });
    });

    it("画面より小さなマップは、余白の内側で動かせる", () => {
      // x は 60 から 1200 - 240 - 120 = 840、y は 120 から 800 - 240 - 140 = 420
      const map = { width: 240, height: 240 };
      const viewport = { width: 1200, height: 800 };
      const clamp = (x: number, y: number) => clampCamera({ x, y, scale: 1 }, map, viewport);
      expect(clamp(500, 300)).toEqual({ x: 500, y: 300, scale: 1 });
      expect(clamp(0, 0)).toEqual({ x: 60, y: 120, scale: 1 });
      expect(clamp(9999, 9999)).toEqual({ x: 840, y: 420, scale: 1 });
    });
  });

  describe("拡大縮小", () => {
    const large = mapPixelSize(100, 80, "square");
    const viewport: Size = { width: 1200, height: 800 };

    it("ヘックスのマップは、横に半マス広い", () => {
      expect(mapPixelSize(10, 5, "square")).toEqual({ width: 480, height: 240 });
      expect(mapPixelSize(10, 5, "hex")).toEqual({ width: 504, height: 240 });
    });

    it("指した位置のマップの点が、拡大しても縮小しても動かない", () => {
      const camera = { x: -1500, y: -1200, scale: 1 };
      const point = { x: 400, y: 300 };
      for (const scale of [0.6, 1.3, 2]) {
        const zoomed = zoomAt(camera, point, scale, large, viewport);
        expect(zoomed.scale).toBeCloseTo(scale);
        expectSamePoint(mapPointUnder(zoomed, point), mapPointUnder(camera, point));
      }
    });

    it("倍率は、マップ全体が入る大きさと 2 倍で止まる", () => {
      const camera = { x: -1500, y: -1200, scale: 1 };
      const center = { x: 600, y: 400 };
      expect(zoomAt(camera, center, 9, large, viewport).scale).toBe(2);
      expect(zoomAt(camera, center, 0.01, large, viewport).scale).toBe(minScale(large, viewport));
      // 縦は (800 - 32) / 3840 = 0.2、横は (1200 - 32) / 4800 = 0.243
      expect(minScale(large, viewport)).toBeCloseTo(0.2);
    });

    it.each([
      { width: 1200, height: 800 },
      { width: 375, height: 667 },
      { width: 810, height: 800 },
    ])("全体を表示すると、マップの四隅が $width x $height の画面に入る", (screen) => {
      const map = mapPixelSize(60, 44, "hex");
      const camera = fitAll(map, screen);
      expect(camera.x).toBeGreaterThanOrEqual(0);
      expect(camera.y).toBeGreaterThanOrEqual(0);
      expect(camera.x + map.width * camera.scale).toBeLessThanOrEqual(screen.width);
      expect(camera.y + map.height * camera.scale).toBeLessThanOrEqual(screen.height);
    });

    it("2 倍でも余る小さなマップは、2 倍で中央に来る", () => {
      // 5x5 マスは等倍で 240px、2 倍で 480px
      const camera = fitAll(mapPixelSize(5, 5, "square"), viewport);
      expect(camera).toEqual({ x: 360, y: 160, scale: 2 });
    });

    it("等倍で全体が入る小さなマップは、等倍より小さくしない", () => {
      const map = mapPixelSize(15, 10, "square");
      const screen = { width: 1920, height: 1080 };
      expect(fitScale(map, screen)).toBeGreaterThan(1);
      expect(minScale(map, screen)).toBe(1);
    });

    it("指の間を広げると倍率が変わり、つまんだ所が指に付いてくる", () => {
      const camera = { x: -1500, y: -1200, scale: 1 };
      const before: [Point, Point] = [
        { x: 300, y: 300 },
        { x: 400, y: 300 },
      ];
      // 間隔は 100px から 150px、中点は (350, 300) から (425, 320)
      const after: [Point, Point] = [
        { x: 350, y: 320 },
        { x: 500, y: 320 },
      ];
      const pinched = pinch(camera, before, after, large, viewport);
      expect(pinched.scale).toBeCloseTo(1.5);
      expectSamePoint(
        mapPointUnder(pinched, { x: 425, y: 320 }),
        mapPointUnder(camera, { x: 350, y: 300 }),
      );
    });

    it("2 本の指が重なっていても、倍率が壊れない", () => {
      const camera = { x: -1500, y: -1200, scale: 1 };
      const same: [Point, Point] = [
        { x: 300, y: 300 },
        { x: 300, y: 300 },
      ];
      const apart: [Point, Point] = [
        { x: 300, y: 300 },
        { x: 400, y: 300 },
      ];
      expect(pinch(camera, same, apart, large, viewport).scale).toBe(1);
    });

    it("ホイールを奥へ回すと拡大、手前で縮小し、行単位でも向きは同じ", () => {
      expect(wheelFactor(-100, 0)).toBeGreaterThan(1);
      expect(wheelFactor(100, 0)).toBeLessThan(1);
      expect(wheelFactor(-3, 1)).toBeCloseTo(wheelFactor(-48, 0));
      expect(wheelFactor(-1, 2)).toBeCloseTo(wheelFactor(-400, 0));
    });

    it("トラックパッドで 2 倍に広げると、マップも 2 倍になる", () => {
      // ブラウザは、ピンチを ctrlKey 付きの細かい wheel に変える。deltaY の合計は -100 × ln(倍率)
      const steps = 20;
      const step = (-100 * Math.log(2)) / steps;
      const total = Array.from({ length: steps }, () => wheelFactor(step, 0, true));
      expect(total.reduce((a, b) => a * b, 1)).toBeCloseTo(2);
    });

    it("Ctrl を押しながらマウスのホイールを回しても、1 目盛りで変わりすぎない", () => {
      expect(wheelFactor(-100, 0, true)).toBeLessThan(1.3);
      expect(wheelFactor(100, 0, true)).toBeGreaterThan(1 / 1.3);
    });
  });

  describe("menuPosition", () => {
    const viewport = { width: 1200, height: 800 };

    it("マスの上辺の中央に出る", () => {
      // 倍率 2 では 1 マス 96px。x = 3 * 96 + 48 + 50、y = 2 * 96 + 60
      const camera = { x: 50, y: 60, scale: 2 };
      expect(menuPosition(3, 2, camera, "square", viewport, ACTION_MENU_SIZE)).toEqual({
        screenX: 386,
        screenY: 252,
      });
    });

    it.each(
      [0.5, 1, 2].flatMap((scale) => [
        { scale, name: "行動", menu: ACTION_MENU_SIZE },
        { scale, name: "生産", menu: PRODUCE_MENU_SIZE },
      ]),
    )("倍率 $scale でも、端のマスの$nameメニューの全体が画面に入る", ({ scale, menu }) => {
      const camera = { x: 0, y: 0, scale };
      const last = globalToGrid({ x: 1199, y: 799 }, camera, "square");
      const end = menuPosition(last.gridX, last.gridY, camera, "square", viewport, menu);
      expect(end.screenX + menu.width).toBeLessThanOrEqual(1200);
      expect(end.screenY + menu.height).toBeLessThanOrEqual(800);

      const outside = { x: -40, y: -40, scale };
      const first = menuPosition(0, 0, outside, "square", viewport, menu);
      expect(first.screenX).toBeGreaterThanOrEqual(10);
      expect(first.screenY).toBe(10);
    });
  });
});
