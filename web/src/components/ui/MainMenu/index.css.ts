import { style } from "@vanilla-extract/css";

// 縦画面では設定欄の上に戦車と海峡を残す
export const scene = style({
  minHeight: "100dvh",
  display: "flex",
  alignItems: "center",
  padding: "32px 6vw",
  background: '#08182e url("/assets/title/strait.webp") right center / cover no-repeat',
  "@media": {
    "screen and (max-aspect-ratio: 1/1), screen and (max-width: 640px)": {
      backgroundSize: "auto 54dvh",
      backgroundPosition: "right top",
      padding: "clamp(150px, 39dvh, 420px) 12px 24px",
      justifyContent: "center",
      alignItems: "start",
    },
  },
});

export const menu = style({ width: "min(100%, 426px)", minWidth: 0 });
export const logo = style({ display: "block", width: "100%", marginBottom: 16 });
