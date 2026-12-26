/**
 * @file mapGestures.ts
 * @description 盤面に触れた指やマウスの動きを、移動、ピンチ、クリックに見分けます。
 */

import { DRAG_THRESHOLD } from "../constants/rendering";
import { type Point, wheelFactor } from "./camera";

/** 入力 1 つから、盤面にすること */
export type GestureEffect =
  | { kind: "none" }
  | { kind: "pan"; dx: number; dy: number }
  | { kind: "pinch"; before: [Point, Point]; after: [Point, Point] }
  | { kind: "tap"; point: Point };

const NONE: GestureEffect = { kind: "none" };

export class MapGestures {
  /** 押しているポインターの、最後の位置。押した順に並ぶ */
  private readonly pointers = new Map<number, Point>();
  private start: Point = { x: 0, y: 0 };
  /** 最初に押してからすべて離すまでに、クリックではなくなったか */
  private moved = false;

  down(id: number, point: Point): void {
    if (this.pointers.size === 0) {
      this.start = point;
      this.moved = false;
    } else {
      // 2 本目が触れたら、指を離してもマスの選択にしない
      this.moved = true;
    }
    this.pointers.set(id, point);
  }

  move(id: number, point: Point): GestureEffect {
    const last = this.pointers.get(id);
    if (!last) return NONE;

    const before = [...this.pointers.values()];
    this.pointers.set(id, point);
    const after = [...this.pointers.values()];
    if (Math.abs(point.x - this.start.x) + Math.abs(point.y - this.start.y) >= DRAG_THRESHOLD) {
      this.moved = true;
    }

    if (after.length === 1) return { kind: "pan", dx: point.x - last.x, dy: point.y - last.y };
    if (after.length === 2) {
      return { kind: "pinch", before: [before[0], before[1]], after: [after[0], after[1]] };
    }
    return NONE;
  }

  up(id: number, point: Point): GestureEffect {
    // 離した位置までの動きも、クリックかどうかの判定に含める
    this.move(id, point);
    const pressed = this.pointers.delete(id);
    return pressed && !this.moved ? { kind: "tap", point } : NONE;
  }

  cancel(id: number): void {
    this.pointers.delete(id);
  }
}

/**
 * ホイールで拡大縮小できるようにします。戻り値は、付けた処理を外す関数です。
 * React の onWheel は passive で、トラックパッドのピンチによるページ全体の拡大を止められないため、
 * 要素に直接付けます。
 */
export const listenWheel = (
  element: HTMLElement,
  onZoom: (point: Point, factor: number) => void,
): (() => void) => {
  const handleWheel = (event: WheelEvent) => {
    event.preventDefault();
    const box = element.getBoundingClientRect();
    onZoom(
      { x: event.clientX - box.left, y: event.clientY - box.top },
      wheelFactor(event.deltaY, event.deltaMode, event.ctrlKey),
    );
  };
  element.addEventListener("wheel", handleWheel, { passive: false });
  return () => element.removeEventListener("wheel", handleWheel);
};
