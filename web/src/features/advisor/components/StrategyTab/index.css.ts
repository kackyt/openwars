import { globalStyle, style } from "@vanilla-extract/css";

/** 作るとよい部隊の表 */
export const orders = style({ fontSize: "14px" });
globalStyle(`${orders} td`, { verticalAlign: "top" });
export const turnColumn = style({ width: "72px" });
export const unitColumn = style({ width: "104px" });
export const costColumn = style({ width: "72px" });

export const unit = style({
  display: "flex",
  flexDirection: "column",
  alignItems: "flex-start",
  gap: "3px",
  fontWeight: 700,
  lineHeight: 1.3,
});

export const cost = style({ whiteSpace: "nowrap", fontVariantNumeric: "tabular-nums" });

export const aim = style({ display: "block", fontWeight: 700, lineHeight: 1.45 });

export const targets = style({
  display: "block",
  marginTop: "3px",
  color: "var(--mantine-color-gray-4)",
  fontSize: "12px",
  lineHeight: 1.45,
});

/** 拠点の持ち主が変わると、いちばん大きく変わること */
export const stake = style({
  display: "block",
  color: "var(--mantine-color-gray-0)",
  fontSize: "14px",
  fontWeight: 700,
  lineHeight: 1.45,
});

export const stakeNote = style({
  display: "block",
  color: "var(--mantine-color-gray-4)",
  fontSize: "12px",
  lineHeight: 1.45,
});
