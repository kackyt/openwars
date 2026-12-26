import { beforeEach, describe, expect, it } from "vitest";
import { fitAll, mapPixelSize, minScale } from "../utils/camera";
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
});
