/**
 * @file cameraStore.ts
 * @description マップの見え方（位置と倍率）の状態。
 * 盤面の操作、拡大縮小のボタン、参謀本部のサイドバーが、同じカメラを動かします。
 */

import { create } from "zustand";
import { CAMERA_MOVE_MS } from "../constants/rendering";
import {
  type Camera,
  type Cell,
  clampCamera,
  fitAll,
  focusOn,
  isCellVisible,
  mapPixelSize,
  type Point,
  pinch,
  type Size,
  type Topology,
  zoomAt,
} from "../utils/camera";

const INITIAL_CAMERA: Camera = { x: 0, y: 0, scale: 1 };

interface CameraState {
  camera: Camera;
  /** 盤面を表示している領域の大きさ (px) */
  viewport: Size;
  map: { columns: number; rows: number; topology: Topology };

  setViewport: (viewport: Size) => void;
  /** マップの大きさか形式が変わったときだけ、見え方を最初に戻します */
  setMap: (columns: number, rows: number, topology: Topology) => void;
  moveTo: (camera: Camera) => void;
  panBy: (dx: number, dy: number) => void;
  /** 2 本の指の動く前と後の位置に合わせて、拡大縮小と移動をします */
  pinch: (before: [Point, Point], after: [Point, Point]) => void;
  /** 画面の `point` を中心に、倍率を `factor` 倍します */
  zoomAt: (point: Point, factor: number) => void;
  zoomCenter: (factor: number) => void;
  fitAll: () => void;
  /** 渡したセルがすべて入るように、見る範囲と倍率を変えます */
  focusCells: (cells: Cell[]) => void;
  /** 渡したセルに見えていないものがあるときだけ、できるだけ倍率を変えずに見せます */
  revealCells: (cells: Cell[]) => void;
}

export const useCameraStore = create<CameraState>((set, get) => {
  const mapSize = () => {
    const { columns, rows, topology } = get().map;
    return mapPixelSize(columns, rows, topology);
  };

  /** 進行中の、見る範囲の移動 */
  let frame = 0;
  /** 見え方をすぐに変えます。進行中の移動があれば、そこでやめます。 */
  const place = (camera: Camera) => {
    cancelAnimationFrame(frame);
    set({ camera });
  };
  /** 見え方を、少しずつ変えます。動きを減らす設定なら、すぐに変えます。 */
  const glide = (to: Camera) => {
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
      place(to);
      return;
    }
    cancelAnimationFrame(frame);
    const from = get().camera;
    const start = performance.now();
    const step = (now: number) => {
      const t = Math.min(1, Math.max(0, now - start) / CAMERA_MOVE_MS);
      const eased = 1 - (1 - t) ** 2;
      const mix = (a: number, b: number) => a + (b - a) * eased;
      set({
        camera:
          t === 1
            ? to
            : { x: mix(from.x, to.x), y: mix(from.y, to.y), scale: mix(from.scale, to.scale) },
      });
      if (t < 1) frame = requestAnimationFrame(step);
    };
    frame = requestAnimationFrame(step);
  };

  return {
    camera: INITIAL_CAMERA,
    viewport: { width: 0, height: 0 },
    map: { columns: 0, rows: 0, topology: "square" },

    setViewport: (viewport) => {
      set({ viewport });
      place(clampCamera(get().camera, mapSize(), viewport));
    },

    setMap: (columns, rows, topology) => {
      const { map, viewport } = get();
      if (map.columns === columns && map.rows === rows && map.topology === topology) return;
      const size = mapPixelSize(columns, rows, topology);
      set({ map: { columns, rows, topology } });
      place(clampCamera(INITIAL_CAMERA, size, viewport));
    },

    moveTo: (camera) => {
      place(clampCamera(camera, mapSize(), get().viewport));
    },

    panBy: (dx, dy) => {
      const { camera } = get();
      get().moveTo({ ...camera, x: camera.x + dx, y: camera.y + dy });
    },

    pinch: (before, after) => {
      const { camera, viewport } = get();
      place(pinch(camera, before, after, mapSize(), viewport));
    },

    zoomAt: (point, factor) => {
      const { camera, viewport } = get();
      place(zoomAt(camera, point, camera.scale * factor, mapSize(), viewport));
    },

    zoomCenter: (factor) => {
      const { viewport } = get();
      get().zoomAt({ x: viewport.width / 2, y: viewport.height / 2 }, factor);
    },

    fitAll: () => {
      place(fitAll(mapSize(), get().viewport));
    },

    focusCells: (cells) => {
      if (cells.length === 0) return;
      const { map, viewport } = get();
      glide(focusOn(cells, map.topology, mapSize(), viewport));
    },

    revealCells: (cells) => {
      const { camera, map, viewport } = get();
      if (cells.every((cell) => isCellVisible(cell, camera, map.topology, viewport))) return;
      glide(focusOn(cells, map.topology, mapSize(), viewport, camera.scale));
    },
  };
});
