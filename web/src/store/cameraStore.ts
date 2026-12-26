/**
 * @file cameraStore.ts
 * @description マップの見え方（位置と倍率）の状態。
 * 盤面の操作、拡大縮小のボタン、助言サイドバーが、同じカメラを動かします。
 */

import { create } from "zustand";
import {
  type Camera,
  clampCamera,
  fitAll,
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
}

export const useCameraStore = create<CameraState>((set, get) => {
  const mapSize = () => {
    const { columns, rows, topology } = get().map;
    return mapPixelSize(columns, rows, topology);
  };

  return {
    camera: INITIAL_CAMERA,
    viewport: { width: 0, height: 0 },
    map: { columns: 0, rows: 0, topology: "square" },

    setViewport: (viewport) => {
      set({ viewport, camera: clampCamera(get().camera, mapSize(), viewport) });
    },

    setMap: (columns, rows, topology) => {
      const { map, viewport } = get();
      if (map.columns === columns && map.rows === rows && map.topology === topology) return;
      const size = mapPixelSize(columns, rows, topology);
      set({
        map: { columns, rows, topology },
        camera: clampCamera(INITIAL_CAMERA, size, viewport),
      });
    },

    moveTo: (camera) => {
      set({ camera: clampCamera(camera, mapSize(), get().viewport) });
    },

    panBy: (dx, dy) => {
      const { camera } = get();
      get().moveTo({ ...camera, x: camera.x + dx, y: camera.y + dy });
    },

    pinch: (before, after) => {
      const { camera, viewport } = get();
      set({ camera: pinch(camera, before, after, mapSize(), viewport) });
    },

    zoomAt: (point, factor) => {
      const { camera, viewport } = get();
      set({ camera: zoomAt(camera, point, camera.scale * factor, mapSize(), viewport) });
    },

    zoomCenter: (factor) => {
      const { viewport } = get();
      get().zoomAt({ x: viewport.width / 2, y: viewport.height / 2 }, factor);
    },

    fitAll: () => {
      set({ camera: fitAll(mapSize(), get().viewport) });
    },
  };
});
