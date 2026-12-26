/**
 * @file defenses.ts
 * @description 守りたい拠点の一覧。
 */
import type { DefenseTarget, Strategy } from "./types";

/**
 * 守る方針の拠点と、敵に取られそうな拠点をまとめ、敵が早く取れる順に並べます。
 * プレイヤーにとっては、どちらも守りを考える拠点です。
 */
export const defensesOf = ({ defenses, other_threats }: Strategy): DefenseTarget[] => {
  const planned = defenses.status === "planned" ? defenses.value : [];
  const turns = (target: DefenseTarget) => target.enemy?.turns ?? Number.POSITIVE_INFINITY;
  return [...planned, ...other_threats].sort((a, b) => turns(a) - turns(b));
};
