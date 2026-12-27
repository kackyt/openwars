import { style } from "@vanilla-extract/css";

/** アプリケーションの全体レイアウトを管理するコンテナスタイル */
export const appContainer = style({
  position: "relative",
  height: "100vh",
  width: "100vw",
  overflow: "hidden",
});

/** 盤面の右上に、ターン表示と参謀本部を開くボタンを縦に並べる領域 */
export const topRightPanels = style({
  position: "absolute",
  top: "20px",
  right: "calc(20px + var(--reserved-right, 0px))",
  zIndex: 100,
  display: "flex",
  flexDirection: "column",
  alignItems: "flex-end",
  gap: "8px",
});
