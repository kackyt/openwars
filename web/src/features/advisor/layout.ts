/**
 * @file layout.ts
 * @description 参謀本部のサイドバーが盤面から取る場所。
 */
import { useWindowSize } from "../../hooks/useWindowSize";
import type { Size } from "../../utils/camera";
import { useAdvisorStore } from "./store/advisorStore";

/** 右側に出すときの幅 (px) */
export const SIDEBAR_WIDTH = 390;
/** これ以上の幅の窓では、右に出す */
const DOCK_MIN_WIDTH = 900;
/** 横長の窓なら、この幅までは右に出す。低い窓で下に出すと、盤面がほとんど残らないため */
const DOCK_MIN_WIDTH_LANDSCAPE = 600;
/** 下に出すときの、窓の高さに対する割合 */
const SHEET_HEIGHT_RATIO = 0.55;

/** 盤面に使わない、右と下の幅 (px) */
export interface ReservedSpace {
  right: number;
  bottom: number;
}

/**
 * サイドバーを出す場所。盤面はその分だけ狭め、重ねることはしません。
 * 重ねると、見せたいマスや End Turn などのボタンが、サイドバーの下に隠れるためです。
 */
export const reservedSpace = (open: boolean, { width, height }: Size): ReservedSpace => {
  if (!open) return { right: 0, bottom: 0 };
  const docked = width >= DOCK_MIN_WIDTH || (width >= DOCK_MIN_WIDTH_LANDSCAPE && width > height);
  return docked
    ? { right: SIDEBAR_WIDTH, bottom: 0 }
    : { right: 0, bottom: Math.round(height * SHEET_HEIGHT_RATIO) };
};

export const useReservedSpace = (): ReservedSpace => {
  const open = useAdvisorStore((state) => state.open);
  return reservedSpace(open, useWindowSize());
};
