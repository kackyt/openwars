import { styleVariants } from "@vanilla-extract/css";

export const content = styleVariants({
  current: {},
  // すぐに届く答えでは、薄くなる前に入れ替わるように、少し待ってから変える
  stale: { opacity: 0.55, pointerEvents: "none", transition: "opacity 120ms ease 100ms" },
});
