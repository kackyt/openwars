import { style } from "@vanilla-extract/css";

/** 盤面を描く領域。指の操作は、ページのスクロールや拡大でなく盤面が受け取る */
export const gameSurface = style({
  touchAction: "none",
});
