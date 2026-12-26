import { style, styleVariants } from "@vanilla-extract/css";
import { SIDEBAR_WIDTH } from "../../layout";

const base = style({
  position: "absolute",
  right: 0,
  bottom: 0,
  zIndex: 150,
  display: "flex",
  flexDirection: "column",
  background: "var(--mantine-color-dark-7)",
});

const BORDER = "1px solid var(--mantine-color-dark-4)";

/** 出す場所。どちらにするかと、盤面を狭める量は layout.ts が決める */
export const sidebar = styleVariants({
  right: [base, { top: 0, width: `${SIDEBAR_WIDTH}px`, borderLeft: BORDER }],
  bottom: [base, { left: 0, height: "var(--reserved-bottom)", borderTop: BORDER }],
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
