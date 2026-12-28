import { style } from "@vanilla-extract/css";

/** 攻める場所の名前。欄を開いて最初に目に入るように大きくする */
export const place = style({
  display: "flex",
  alignItems: "center",
  gap: "8px",
  color: "var(--mantine-color-gray-0)",
  fontSize: "20px",
  fontWeight: 700,
  lineHeight: 1.3,
});

/** 左に攻撃する部隊、右に狙う敵 */
export const sides = style({
  display: "grid",
  gridTemplateColumns: "1fr 1fr",
  gap: "8px",
});

export const side = style({
  padding: "8px 10px",
  borderRadius: "9px",
  background: "var(--mantine-color-dark-6)",
});

export const sideTitle = style({
  display: "block",
  marginBottom: "4px",
  color: "var(--mantine-color-gray-4)",
  fontSize: "12px",
});

export const units = style({ listStyle: "none", margin: 0, padding: 0 });

export const unit = style({
  display: "flex",
  alignItems: "center",
  gap: "6px",
  fontSize: "13px",
  fontWeight: 700,
  lineHeight: 1.3,
});

/** 見出しと値を並べた表 */
export const facts = style({
  display: "grid",
  gridTemplateColumns: "84px minmax(0, 1fr)",
  alignItems: "baseline",
  gap: "6px",
  margin: 0,
});

export const factName = style({ color: "var(--mantine-color-gray-4)", fontSize: "12px" });

export const fact = style({ margin: 0, fontSize: "14px", fontWeight: 700 });

export const reason = style({ marginLeft: "8px", fontSize: "12px", fontWeight: 400 });
