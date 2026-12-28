import { style, styleVariants } from "@vanilla-extract/css";

/** 行を並べる一覧 */
export const list = style({ listStyle: "none", margin: 0, padding: 0 });

/** 欄の中のまとまりの見出し。本文より先に目に入るように、金の線を付けて白く大きくする */
export const sectionHeader = style({
  display: "flex",
  alignItems: "center",
  justifyContent: "space-between",
  gap: "8px",
  marginBottom: "8px",
  padding: "3px 0 3px 10px",
  borderLeft: "4px solid #ffc936",
  borderBottom: "1px solid var(--mantine-color-dark-4)",
});

export const sectionTitle = style({
  color: "var(--mantine-color-gray-0)",
  fontSize: "15px",
  fontWeight: 700,
});

/** 一覧の番号と印。マップの印と、形と色をそろえる */
const markBase = style({
  flexShrink: 0,
  minWidth: "24px",
  height: "24px",
  padding: "0 4px",
  display: "inline-grid",
  placeItems: "center",
  borderRadius: "12px",
  fontWeight: 700,
  fontSize: "13px",
});

export const mark = styleVariants({
  plain: [markBase, { background: "#fff", color: "#111" }],
  gold: [markBase, { background: "#ffc936", color: "#2a1f00" }],
  shield: [
    markBase,
    { background: "#7fe3ff", color: "#05313d", borderRadius: "6px 6px 12px 12px" },
  ],
  danger: [markBase, { background: "#ff5a4f", color: "#2a0300" }],
  caution: [markBase, { background: "#ffb066", color: "#2a0300" }],
  muted: [markBase, { background: "#cfd6dd", color: "#111" }],
});

/** 数値を大きく見せるカード */
export const card = style({
  display: "grid",
  gridTemplateColumns: "38px minmax(0, 1fr)",
  gap: "2px 8px",
  padding: "8px 10px",
  borderRadius: "9px",
  background: "var(--mantine-color-dark-6)",
});

export const cardIcon = style({ gridRow: "span 2" });

export const cardValue = style({
  fontSize: "18px",
  fontWeight: 700,
  lineHeight: 1.2,
  whiteSpace: "nowrap",
  fontVariantNumeric: "tabular-nums",
});

export const cardWide = style({ gridColumn: "1 / -1" });

export const cards = style({
  display: "grid",
  gridTemplateColumns: "repeat(2, minmax(0, 1fr))",
  gap: "8px",
});

/** 10 段階の目盛り */
export const cells = style({
  gridColumn: "1 / -1",
  display: "grid",
  gridTemplateColumns: "repeat(10, 1fr)",
  gap: "2px",
  height: "11px",
  marginTop: "4px",
});

const LEFT = "#6fd08c";
const LOST = "#454d57";
export const cell = styleVariants({
  left: { borderRadius: "2px", background: LEFT },
  // 乱数しだいで残る分は、色だけでなく斜線でも区別する
  maybe: {
    borderRadius: "2px",
    background: `repeating-linear-gradient(135deg, ${LEFT} 0 3px, ${LOST} 3px 6px)`,
  },
  lost: { borderRadius: "2px", background: LOST },
});
