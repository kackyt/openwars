import { style } from "@vanilla-extract/css";

/** 盤面を描く領域。指の操作は、ページのスクロールや拡大でなく盤面が受け取る */
export const gameSurface = style({
  touchAction: "none",
  // 背景だけを暗くぼかし、透明なキャンバス上の地形やユニットは鮮明に保つ
  position: "relative",
  isolation: "isolate",
  overflow: "hidden",
  backgroundColor: "#08182e",
  "::before": {
    content: '""',
    position: "absolute",
    inset: -8,
    zIndex: -1,
    background: 'url("/assets/title/strait.webp") right center / cover no-repeat',
    filter: "blur(3px) saturate(0.65)",
    opacity: 0.26,
  },
  // canvas の下に行の余白ができて、画面全体が縦に動くのを防ぐ
  lineHeight: 0,
});
