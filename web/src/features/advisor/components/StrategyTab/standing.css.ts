import { style, styleVariants } from "@vanilla-extract/css";

// 手番表示の緑軍と青軍に合わせる。暗い背景で色覚の違いがあっても見分けられる組み合わせ
const COLORS = { green: "#37b24d", blue: "#228be6" };

export const fill = styleVariants(COLORS, (color) => ({ background: color }));

/** 「自軍」「敵軍」の札 */
export const chip = styleVariants(COLORS, (color) => ({
  padding: "1px 10px",
  borderRadius: "999px",
  background: color,
  color: "#08130a",
  fontSize: "12px",
  fontWeight: 700,
}));

export const chips = style({ display: "flex", justifyContent: "space-between" });

/** 総合評価の 3 段の目盛り */
export const scale = style({
  display: "grid",
  gridTemplateColumns: "1fr 1fr 1fr",
  gap: "3px",
  marginBottom: "4px",
});

export const step = style({
  padding: "7px 0",
  borderRadius: "6px",
  color: "var(--mantine-color-dark-2)",
  fontSize: "13px",
  textAlign: "center",
  selectors: {
    // 点灯する段の地の色は、陣営の色のクラスで塗る。ここで地の色を指定すると上書きしてしまう
    "&[data-active=false]": { background: "var(--mantine-color-dark-6)" },
    "&[data-active=true]": { color: "#08130a", fontSize: "15px", fontWeight: 700 },
  },
});

/** 互角の段の点灯色。どちらの軍の色にも見えない灰色 */
export const even = style({ background: "#ced4da" });

/** 両軍の値を左右に置いた比率のバー */
export const ratio = style({
  display: "grid",
  gridTemplateColumns: "2.4em minmax(0, 1fr) 2.4em",
  alignItems: "center",
  gap: "6px",
});

export const share = style({
  fontSize: "16px",
  fontWeight: 700,
  fontVariantNumeric: "tabular-nums",
  selectors: { "&:last-child": { textAlign: "right" } },
});

export const track = style({
  position: "relative",
  display: "flex",
  gap: "2px",
  height: "12px",
  borderRadius: "6px",
  overflow: "hidden",
  background: "#454d57",
});

/** 互角の位置の目印 */
export const middle = style({
  position: "absolute",
  top: 0,
  bottom: 0,
  left: "calc(50% - 1px)",
  width: "2px",
  background: "#fff",
});

export const none = style({ color: "var(--mantine-color-dimmed)", fontSize: "12px" });

/** 項目ごとの比較の表。左が自軍、右が敵軍 */
export const table = style({ width: "100%", borderCollapse: "collapse", marginTop: "4px" });

export const name = style({
  display: "block",
  marginBottom: "3px",
  color: "var(--mantine-color-gray-4)",
  fontSize: "12px",
  fontWeight: 400,
  textAlign: "center",
});

export const value = style({
  width: "74px",
  padding: "7px 0 0",
  verticalAlign: "bottom",
  fontSize: "13px",
  fontWeight: 700,
  whiteSpace: "nowrap",
  fontVariantNumeric: "tabular-nums",
  selectors: { "&:last-child": { textAlign: "right" } },
});

/** 戦力比の、合計 100 の値。下に実数を小さく添える */
export const percent = style({ display: "block", fontSize: "22px", lineHeight: 1.1 });

export const meter = style({ padding: "7px 6px 0", fontWeight: 400 });

export const region = style({
  display: "grid",
  gridTemplateColumns: "72px minmax(0, 1fr)",
  alignItems: "center",
  gap: "6px",
});
