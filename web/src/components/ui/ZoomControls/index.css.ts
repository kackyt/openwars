import { style } from "@vanilla-extract/css";

/** 盤面の右下に縦に並べる、拡大縮小のボタン */
export const zoomControlsContainer = style({
  position: "absolute",
  right: "calc(20px + var(--reserved-right, 0px))",
  bottom: "calc(20px + var(--reserved-bottom, 0px))",
  zIndex: 100,
});
