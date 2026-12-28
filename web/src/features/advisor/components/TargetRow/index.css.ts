import { style } from "@vanilla-extract/css";

export const row = style({
  display: "grid",
  gridTemplateColumns: "1fr auto",
  alignItems: "center",
  borderRadius: "7px",
  selectors: {
    "&:hover, &[data-selected=true]": { background: "var(--mantine-color-dark-5)" },
  },
});

export const button = style({
  all: "unset",
  boxSizing: "border-box",
  cursor: "pointer",
  display: "flex",
  alignItems: "center",
  gap: "8px",
  minWidth: 0,
  padding: "5px 8px",
  borderRadius: "7px",
  selectors: {
    "&:focus-visible": { outline: "2px solid var(--mantine-color-yellow-5)" },
  },
});

/** 絵の幅だけ下げて、本文の左端にそろえる */
export const footerCell = style({ gridColumn: "1 / -1", padding: "0 8px 7px 48px" });

export const text = style({ flex: 1, minWidth: 0 });
