import { style } from "@vanilla-extract/css";

/** 盤面を描く領域。指の操作は、ページのスクロールや拡大でなく盤面が受け取る */
export const gameSurface = style({
  touchAction: "none",
  // canvas の下に行の余白ができて、画面全体が縦に動くのを防ぐ
  lineHeight: 0,
});
