import { style } from "@vanilla-extract/css";

/** 盤面の右下に縦に並べる、拡大縮小のボタン */
export const zoomControlsContainer = style({
  position: "absolute",
  right: "20px",
  bottom: "20px",
  zIndex: 100,
});
