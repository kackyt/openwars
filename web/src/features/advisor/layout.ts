/**
 * @file layout.ts
 * @description 助言サイドバーが盤面から取る場所。
 */
import { useWindowSize } from "../../hooks/useWindowSize";
import type { Size } from "../../utils/camera";
import { useAdvisorStore } from "./store/advisorStore";

/** 右側に出すときの幅 (px) */
export const SIDEBAR_WIDTH = 390;
/** これ以上の幅の窓では、盤面を狭めて並べる。狭い窓では盤面に重ねる */
const DOCK_MIN_WIDTH = 900;
/** これより狭い窓では、盤面が隠れないように下に出す */
export const SHEET_MAX_WIDTH = 600;
/** 下に出すときの、窓の高さに対する割合 */
export const SHEET_HEIGHT_RATIO = 0.55;

/** 盤面に使わない、右と下の幅 (px) */
export interface ReservedSpace {
  right: number;
  bottom: number;
}

export const reservedSpace = (open: boolean, windowSize: Size): ReservedSpace => {
  const { width, height } = windowSize;
  if (!open) return { right: 0, bottom: 0 };
  if (width < SHEET_MAX_WIDTH) {
    return { right: 0, bottom: Math.round(height * SHEET_HEIGHT_RATIO) };
  }
  return { right: width >= DOCK_MIN_WIDTH ? SIDEBAR_WIDTH : 0, bottom: 0 };
};

export const useReservedSpace = (): ReservedSpace => {
  const open = useAdvisorStore((state) => state.open);
  return reservedSpace(open, useWindowSize());
};
