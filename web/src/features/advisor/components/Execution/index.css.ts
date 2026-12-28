import { style } from "@vanilla-extract/css";

/** 任せた手を、打った順に並べる一覧 */
export const log = style({ listStyle: "none", margin: 0, padding: 0 });

export const entry = style({
  display: "grid",
  gridTemplateColumns: "24px 28px minmax(0, 1fr)",
  gap: "8px",
  alignItems: "start",
  padding: "7px 0",
  selectors: {
    "& + &": { borderTop: "1px solid var(--mantine-color-dark-5)" },
  },
});

export const label = style({
  fontSize: "14px",
  lineHeight: 1.45,
  // 部隊の名前と座標を、途中で折り返さない
  wordBreak: "keep-all",
});
