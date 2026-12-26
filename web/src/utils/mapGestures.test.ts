import { beforeEach, describe, expect, it, vi } from "vitest";
import { listenWheel, MapGestures } from "./mapGestures";

describe("MapGestures", () => {
  let gestures: MapGestures;

  beforeEach(() => {
    gestures = new MapGestures();
  });

  it("少しだけ動いて離すと、離した位置の tap になる", () => {
    gestures.down(1, { x: 100, y: 100 });
    gestures.move(1, { x: 104, y: 105 });
    expect(gestures.up(1, { x: 104, y: 105 })).toEqual({ kind: "tap", point: { x: 104, y: 105 } });
  });

  it("押したまま動くと、直前の位置からの差だけ pan する", () => {
    gestures.down(1, { x: 100, y: 100 });
    expect(gestures.move(1, { x: 130, y: 90 })).toEqual({ kind: "pan", dx: 30, dy: -10 });
    expect(gestures.move(1, { x: 135, y: 90 })).toEqual({ kind: "pan", dx: 5, dy: 0 });
  });

  it("大きく動いてから元の位置で離しても、tap にならない", () => {
    gestures.down(1, { x: 100, y: 100 });
    gestures.move(1, { x: 200, y: 100 });
    gestures.move(1, { x: 100, y: 100 });
    expect(gestures.up(1, { x: 100, y: 100 })).toEqual({ kind: "none" });
  });

  it("押していないポインターの動きでは、何も起きない", () => {
    expect(gestures.move(1, { x: 200, y: 100 })).toEqual({ kind: "none" });
    expect(gestures.up(1, { x: 200, y: 100 })).toEqual({ kind: "none" });
  });

  it("2 本目の指が触れると、動く前と後の 2 点を渡す pinch になる", () => {
    gestures.down(1, { x: 100, y: 100 });
    gestures.down(2, { x: 200, y: 100 });
    expect(gestures.move(2, { x: 250, y: 100 })).toEqual({
      kind: "pinch",
      before: [
        { x: 100, y: 100 },
        { x: 200, y: 100 },
      ],
      after: [
        { x: 100, y: 100 },
        { x: 250, y: 100 },
      ],
    });
  });

  it("ピンチの後に 1 本ずつ離しても、マップが飛ばず、tap にもならない", () => {
    gestures.down(1, { x: 100, y: 100 });
    gestures.down(2, { x: 200, y: 100 });
    gestures.move(2, { x: 203, y: 100 });
    expect(gestures.up(1, { x: 100, y: 100 })).toEqual({ kind: "none" });
    // 残った指は、その指の直前の位置から動く
    expect(gestures.move(2, { x: 205, y: 101 })).toEqual({ kind: "pan", dx: 2, dy: 1 });
    expect(gestures.up(2, { x: 205, y: 101 })).toEqual({ kind: "none" });
  });

  it("ピンチが終わった後は、また tap できる", () => {
    gestures.down(1, { x: 100, y: 100 });
    gestures.down(2, { x: 200, y: 100 });
    gestures.up(1, { x: 100, y: 100 });
    gestures.up(2, { x: 200, y: 100 });
    gestures.down(3, { x: 50, y: 50 });
    expect(gestures.up(3, { x: 50, y: 50 })).toEqual({ kind: "tap", point: { x: 50, y: 50 } });
  });

  it("ブラウザに取り消された指は、残らない", () => {
    gestures.down(1, { x: 100, y: 100 });
    gestures.cancel(1);
    gestures.down(2, { x: 200, y: 100 });
    expect(gestures.move(2, { x: 230, y: 100 })).toEqual({ kind: "pan", dx: 30, dy: 0 });
  });
});

describe("listenWheel", () => {
  const wheel = (init: WheelEventInit) =>
    new WheelEvent("wheel", { bubbles: true, cancelable: true, ...init });

  it("トラックパッドのピンチでもページを拡大させず、要素の中の位置と倍率を渡す", () => {
    const element = document.createElement("div");
    element.getBoundingClientRect = () => new DOMRect(30, 20, 500, 400);
    const onZoom = vi.fn();
    listenWheel(element, onZoom);

    const event = wheel({ deltaY: -100, ctrlKey: true, clientX: 130, clientY: 220 });
    element.dispatchEvent(event);

    expect(event.defaultPrevented).toBe(true);
    expect(onZoom).toHaveBeenCalledTimes(1);
    const [point, factor] = onZoom.mock.calls[0];
    expect(point).toEqual({ x: 100, y: 200 });
    expect(factor).toBeGreaterThan(1);
  });

  it("外した後は反応しない", () => {
    const element = document.createElement("div");
    const onZoom = vi.fn();
    const stop = listenWheel(element, onZoom);
    stop();
    element.dispatchEvent(wheel({ deltaY: 100 }));
    expect(onZoom).not.toHaveBeenCalled();
  });
});
