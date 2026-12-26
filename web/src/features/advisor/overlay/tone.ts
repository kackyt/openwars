/**
 * @file tone.ts
 * @description 印の色。役割ごとに、サイドバーの一覧の印と同じ色を使います。
 */
import type { Tone } from "./model";

export const TONE_COLOR: Record<Tone, number> = {
  plain: 0xffffff,
  own: 0x9fe8b4,
  enemy: 0xff8a80,
  gold: 0xffc936,
  shield: 0x7fe3ff,
  danger: 0xff5a4f,
  caution: 0xffb066,
  muted: 0xcfd6dd,
};

/** 色を塗った印の上に置く文字の色 */
export const INK_COLOR: Record<Tone, number> = {
  plain: 0x111111,
  own: 0x0d2b16,
  enemy: 0x2a0300,
  gold: 0x2a1f00,
  shield: 0x05313d,
  danger: 0x2a0300,
  caution: 0x2a0300,
  muted: 0x111111,
};
