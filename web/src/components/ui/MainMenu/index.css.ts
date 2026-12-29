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

// Mantine の標準背景色より優先し、設定欄の背後に海峡を透かす
export const panel = style({
  padding: "var(--mantine-spacing-lg)",
  selectors: {
    [`${menu} &`]: { backgroundColor: "rgba(8, 24, 46, 0.91)" },
  },
});

// ゲーム開始を黄色で強調し、ロードは枠線だけにする
export const startButton = style({
  marginTop: "var(--mantine-spacing-xs)",
  selectors: {
    [`${menu} &`]: { backgroundColor: "#ffbe31" },
    [`${menu} &:not([data-loading])`]: { color: "#101f36" },
    [`${menu} &:hover:not(:disabled)`]: { backgroundColor: "#e0a62a" },
  },
});

export const loadButton = style({
  selectors: {
    [`${menu} &`]: {
      color: "var(--mantine-color-gray-3)",
      borderColor: "currentColor",
      backgroundColor: "transparent",
    },
    [`${menu} &:hover`]: { backgroundColor: "rgba(255, 255, 255, 0.1)" },
  },
});
