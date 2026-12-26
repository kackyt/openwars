import { style, styleVariants } from "@vanilla-extract/css";

export const panel = style({
  display: "flex",
  flexDirection: "column",
  flexShrink: 0,
  background: "var(--mantine-color-dark-8)",
});

/** 上の欄との境目。つかんで高さを変える */
export const handle = style({
  height: "10px",
  cursor: "ns-resize",
  touchAction: "none",
  background: "var(--mantine-color-dark-6)",
  borderTop: "1px solid var(--mantine-color-dark-4)",
  display: "grid",
  placeItems: "center",
  selectors: {
    "&::after": {
      content: "",
      width: "38px",
      height: "3px",
      borderRadius: "2px",
      background: "var(--mantine-color-dark-2)",
    },
    "&:focus-visible": { outline: "2px solid var(--mantine-color-yellow-5)" },
  },
});

export const content = style({
  flex: 1,
  minHeight: 0,
  display: "flex",
  flexDirection: "column",
  gap: "6px",
  padding: "0 14px 12px",
});

export const log = style({ flex: 1, minHeight: 0, overflowY: "auto" });

const message = style({
  borderRadius: "10px",
  padding: "8px 12px",
  margin: "6px 0",
  fontSize: "14px",
  whiteSpace: "pre-wrap",
  overflowWrap: "anywhere",
});

export const messages = styleVariants({
  question: [message, { marginLeft: "44px", background: "var(--mantine-color-blue-9)" }],
  answer: [message, { background: "var(--mantine-color-dark-6)" }],
  // LLM の見立ては、色だけでなく枠の線と見出しでも区別する
  opinion: [
    message,
    {
      background: "transparent",
      border: "1px dashed var(--mantine-color-grape-4)",
    },
  ],
});

const chipBase = style({
  all: "unset",
  cursor: "pointer",
  borderRadius: "5px",
  padding: "0 5px",
  fontWeight: 600,
  selectors: {
    "&:focus-visible": { outline: "2px solid var(--mantine-color-yellow-5)" },
  },
});

export const chips = styleVariants({
  unit: [chipBase, { background: "#ffffff22", boxShadow: "inset 0 0 0 1px #fff" }],
  base: [chipBase, { background: "#ffc93626", boxShadow: "inset 0 0 0 1px #ffc936" }],
  move: [chipBase, { background: "#7fe3ff26", boxShadow: "inset 0 0 0 1px #7fe3ff" }],
});
