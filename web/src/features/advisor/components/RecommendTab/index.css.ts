import { style } from "@vanilla-extract/css";

// 一覧の番号の金色（parts.css.ts の mark.gold）とそろえる
const GOLD = "#ffc936";
const ON_GOLD = "#2a1f00";

/** 点数で比べずに決めた手に付ける札 */
export const planTag = style({
  position: "relative",
  zIndex: 1,
  display: "inline-flex",
  alignItems: "center",
  gap: "5px",
  padding: "3px 9px 3px 8px",
  whiteSpace: "nowrap",
  borderRadius: "6px",
  background: GOLD,
  color: ON_GOLD,
  fontSize: "14px",
  fontWeight: 700,
  lineHeight: 1.4,
  cursor: "help",
});

/** おすすめの手の説明。候補の一覧より先に目に入るように囲む */
export const reason = style({
  padding: "8px 12px",
  borderLeft: `4px solid ${GOLD}`,
  borderRadius: "4px 9px 9px 4px",
  background: "var(--mantine-color-dark-6)",
});

export const reasonTitle = style({
  display: "flex",
  alignItems: "center",
  gap: "6px",
  marginBottom: "2px",
  color: GOLD,
  fontSize: "13px",
  fontWeight: 700,
});

/** 候補の表 */
export const table = style({ fontSize: "14px" });
export const ratingColumn = style({ width: "62px" });
export const resultColumn = style({ width: "76px" });
export const compareColumn = style({ width: "40px", whiteSpace: "nowrap" });

export const rankCell = style({
  display: "grid",
  justifyItems: "center",
  gap: "4px",
  width: "28px",
});

export const row = style({
  // 行のどこを押しても選べるように、行動のボタンを行全体へ広げる基準にする
  position: "relative",
  selectors: {
    "&:hover, &[data-selected=true]": { background: "var(--mantine-color-dark-5)" },
  },
});

export const move = style({
  all: "unset",
  display: "block",
  cursor: "pointer",
  lineHeight: 1.45,
  // 部隊の名前と座標を、途中で折り返さない
  wordBreak: "keep-all",
  selectors: {
    "&::after": { content: '""', position: "absolute", inset: 0 },
    "&:focus-visible::after": { outline: "2px solid var(--mantine-color-yellow-5)" },
  },
});

/** 行全体に広げたボタンより手前に置き、別に操作できるようにする */
export const above = style({ position: "relative", zIndex: 1 });

/** 手の表記の下の、実行のボタン。ボタンの外を押したときは、行を選ぶ */
export const execute = style([above, { width: "fit-content", marginTop: "5px" }]);

export const ratingValue = style({
  display: "block",
  fontSize: "18px",
  fontWeight: 700,
  lineHeight: 1.2,
  fontVariantNumeric: "tabular-nums",
});

export const ratingTrack = style({
  display: "block",
  height: "6px",
  marginTop: "3px",
  borderRadius: "3px",
  overflow: "hidden",
  background: "#454d57",
});

export const ratingBar = style({
  display: "block",
  height: "100%",
  borderRadius: "0 3px 3px 0",
  background: GOLD,
});

export const resultName = style({
  display: "block",
  color: "var(--mantine-color-gray-5)",
  fontSize: "12px",
});

export const resultValue = style({
  fontWeight: 700,
  whiteSpace: "nowrap",
  fontVariantNumeric: "tabular-nums",
});
