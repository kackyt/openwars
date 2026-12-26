import { style } from "@vanilla-extract/css";
import { SHEET_HEIGHT_RATIO, SHEET_MAX_WIDTH, SIDEBAR_WIDTH } from "../../layout";

/** 画面の右側に、上から下まで出す。スマートフォンの幅では下に出す */
export const sidebar = style({
  position: "absolute",
  top: 0,
  right: 0,
  bottom: 0,
  width: `${SIDEBAR_WIDTH}px`,
  zIndex: 150,
  display: "flex",
  flexDirection: "column",
  background: "var(--mantine-color-dark-7)",
  borderLeft: "1px solid var(--mantine-color-dark-4)",
  "@media": {
    [`(max-width: ${SHEET_MAX_WIDTH - 0.02}px)`]: {
      top: "auto",
      left: 0,
      width: "auto",
      height: `${SHEET_HEIGHT_RATIO * 100}%`,
      borderLeft: "none",
      borderTop: "1px solid var(--mantine-color-dark-4)",
    },
  },
});

export const header = style({
  display: "grid",
  gridTemplateColumns: "1fr 44px",
  alignItems: "center",
  flexShrink: 0,
});

/** 見ている欄。はみ出した分は、この中だけで動かす */
export const body = style({
  flex: 1,
  minHeight: 0,
  overflowY: "auto",
  padding: "12px 14px",
});
