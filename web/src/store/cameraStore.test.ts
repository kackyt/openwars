import { beforeEach, describe, expect, it, vi } from "vitest";
import { fitAll, gridToGlobal, mapPixelSize, minScale } from "../utils/camera";
import { useCameraStore } from "./cameraStore";

const PHONE = { width: 375, height: 667 };
const DESKTOP = { width: 1920, height: 1080 };

describe("cameraStore", () => {
  beforeEach(() => {
    useCameraStore.setState(useCameraStore.getInitialState(), true);
    useCameraStore.getState().setViewport(DESKTOP);
    useCameraStore.getState().setMap(100, 80, "square");
  });

  it("最小の倍率のまま画面を広げると、倍率が新しい下限まで上がる", () => {
    const { setViewport, fitAll: showAll } = useCameraStore.getState();
    setViewport(PHONE);
    showAll();
    const small = useCameraStore.getState().camera.scale;

    setViewport(DESKTOP);

    const lowest = minScale(mapPixelSize(100, 80, "square"), DESKTOP);
    expect(lowest).toBeGreaterThan(small);
    expect(useCameraStore.getState().camera.scale).toBe(lowest);
  });

  it("大きさの違うマップに変わると、等倍の初期位置に戻る", () => {
    const store = useCameraStore.getState();
    store.moveTo({ x: -800, y: -600, scale: 1.5 });

    store.setMap(60, 44, "hex");

    expect(useCameraStore.getState().camera).toEqual({ x: 0, y: 0, scale: 1 });
  });

  it("同じ大きさのマップでは、位置と倍率を保つ", () => {
    const store = useCameraStore.getState();
    store.moveTo({ x: -800, y: -600, scale: 1.5 });

    store.setMap(100, 80, "square");

    expect(useCameraStore.getState().camera).toEqual({ x: -800, y: -600, scale: 1.5 });
  });

  it("moveTo は、スクロールの限界を超えない", () => {
    useCameraStore.getState().moveTo({ x: 9999, y: 9999, scale: 1 });
    expect(useCameraStore.getState().camera).toEqual({ x: 60, y: 120, scale: 1 });
  });

  it("続けて動かした分が、すべて足される", () => {
    const store = useCameraStore.getState();
    store.moveTo({ x: -800, y: -600, scale: 1.5 });
    // 再描画を待たずに 2 回届いても、1 回目を取りこぼさない
    store.panBy(-10, 5);
    store.panBy(-20, 5);
    expect(useCameraStore.getState().camera).toEqual({ x: -830, y: -590, scale: 1.5 });
  });

  it("pinch は、指の間隔の比だけ倍率を変える", () => {
    const store = useCameraStore.getState();
    store.moveTo({ x: -800, y: -600, scale: 1 });
    store.pinch(
      [
        { x: 300, y: 300 },
        { x: 400, y: 300 },
      ],
      [
        { x: 300, y: 300 },
        { x: 450, y: 300 },
      ],
    );
    expect(useCameraStore.getState().camera.scale).toBeCloseTo(1.5);
  });

  it("zoomCenter は、画面の中央に見えている点を動かさない", () => {
    const store = useCameraStore.getState();
    store.moveTo({ x: -1500, y: -1200, scale: 1 });

    store.zoomCenter(1.25);

    const { camera } = useCameraStore.getState();
    expect(camera.scale).toBe(1.25);
    expect((960 - camera.x) / camera.scale).toBeCloseTo(960 + 1500);
    expect((540 - camera.y) / camera.scale).toBeCloseTo(540 + 1200);
  });

  it("fitAll は、今のマップと画面に合わせる", () => {
    useCameraStore.getState().fitAll();
    expect(useCameraStore.getState().camera).toEqual(
      fitAll(mapPixelSize(100, 80, "square"), DESKTOP),
    );
  });

  describe("見る範囲の移動", () => {
    beforeEach(() => {
      // 動きを減らす設定では、すぐに移る
      vi.spyOn(window, "matchMedia").mockReturnValue({ matches: true } as MediaQueryList);
      useCameraStore.getState().setViewport({ width: 810, height: 800 });
      return () => vi.restoreAllMocks();
    });

    const isVisible = (cell: { x: number; y: number }) => {
      const { camera, map, viewport } = useCameraStore.getState();
      const corner = gridToGlobal(cell.x, cell.y, camera, map.topology);
      const size = 48 * camera.scale;
      return (
        corner.x >= 0 &&
        corner.y >= 0 &&
        corner.x + size <= viewport.width &&
        corner.y + size <= viewport.height
      );
    };

    it.each([
      [
        "離れた 2 マス",
        [
          { x: 10, y: 10 },
          { x: 40, y: 25 },
        ],
      ],
      ["1 マス", [{ x: 50, y: 40 }]],
      [
        "マップの四隅",
        [
          { x: 0, y: 0 },
          { x: 99, y: 79 },
        ],
      ],
      [
        "右下の端",
        [
          { x: 98, y: 78 },
          { x: 99, y: 79 },
        ],
      ],
    ])("focusCells の後、%sがすべて画面に入る", (_, cells) => {
      useCameraStore.getState().focusCells(cells);
      expect(cells.every(isVisible)).toBe(true);
      expect(useCameraStore.getState().camera.scale).toBeLessThanOrEqual(1.5);
    });

    it.each([
      ["focusCells", "左下", { x: 0, y: 79 }],
      ["focusCells", "右上", { x: 99, y: 0 }],
      ["revealCells", "左下", { x: 0, y: 79 }],
      ["revealCells", "右上", { x: 99, y: 0 }],
    ] as const)("%s は、%sのマスを、上下の隅のパネルの裏に置かない", (move, _, cell) => {
      const store = useCameraStore.getState();
      // そのマスが、画面の中ではあるがパネルの裏に来る位置から始める
      store.moveTo({ x: cell.x === 0 ? 0 : -9999, y: cell.y === 0 ? 0 : -9999, scale: 1 });
      const { map } = useCameraStore.getState();
      const { camera: before } = useCameraStore.getState();
      const at = gridToGlobal(cell.x, cell.y, before, map.topology);
      store.moveTo({ ...before, y: before.y + (cell.y === 0 ? 20 - at.y : 740 - at.y) });

      store[move]([cell]);

      const { camera } = useCameraStore.getState();
      const corner = gridToGlobal(cell.x, cell.y, camera, map.topology);
      expect(corner.y).toBeGreaterThanOrEqual(110);
      expect(corner.y + 48 * camera.scale).toBeLessThanOrEqual(800 - 110);
    });

    it("低い画面でも、見せるマスが画面に入る", () => {
      useCameraStore.getState().setViewport({ width: 375, height: 300 });
      const cells = [
        { x: 10, y: 10 },
        { x: 16, y: 15 },
      ];
      useCameraStore.getState().focusCells(cells);
      expect(cells.every(isVisible)).toBe(true);
    });

    it("revealCells は、すべて見えているなら動かさない", () => {
      const store = useCameraStore.getState();
      store.moveTo({ x: -480, y: -480, scale: 1 });
      const before = useCameraStore.getState().camera;
      store.revealCells([{ x: 12, y: 14 }]);
      expect(useCameraStore.getState().camera).toEqual(before);
    });

    it("revealCells は、見えないマスがあれば、倍率を変えずに見える所へ動かす", () => {
      const store = useCameraStore.getState();
      store.moveTo({ x: -480, y: -480, scale: 1 });
      const cells = [
        { x: 60, y: 50 },
        { x: 62, y: 51 },
      ];
      store.revealCells(cells);
      expect(cells.every(isVisible)).toBe(true);
      expect(useCameraStore.getState().camera.scale).toBe(1);
    });

    it("revealCells は、今の倍率では入りきらない範囲なら、入る倍率まで縮める", () => {
      const store = useCameraStore.getState();
      store.moveTo({ x: -480, y: -480, scale: 2 });
      const cells = [
        { x: 10, y: 10 },
        { x: 40, y: 25 },
      ];
      store.revealCells(cells);
      expect(cells.every(isVisible)).toBe(true);
    });

    it("マスがなければ何もしない", () => {
      const before = useCameraStore.getState().camera;
      useCameraStore.getState().focusCells([]);
      useCameraStore.getState().revealCells([]);
      expect(useCameraStore.getState().camera).toEqual(before);
    });

    it("動いている途中でドラッグすると、そこで止まる", async () => {
      vi.spyOn(window, "matchMedia").mockReturnValue({ matches: false } as MediaQueryList);
      const store = useCameraStore.getState();
      store.focusCells([{ x: 90, y: 70 }]);
      store.panBy(-5, 0);
      const stopped = useCameraStore.getState().camera;
      await new Promise((resolve) => setTimeout(resolve, 60));
      expect(useCameraStore.getState().camera).toEqual(stopped);
    });
  });
});
