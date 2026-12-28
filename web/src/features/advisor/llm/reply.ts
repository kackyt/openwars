/**
 * @file reply.ts
 * @description LLM の返答を、文、部隊や拠点の札、LLM の見立てに分けます。
 * 返答は文字として扱い、HTML として解釈しません。
 */
import type { PropertyData, UnitData } from "../../../types/game";
import { propertyAt, propertyLabel, unitLabel, unitName } from "../labels";
import type { Cell } from "../types";
import type { NamedMove } from "./tools";

/** 返答が触れた部隊、拠点、手 */
export type Ref =
  | { kind: "unit"; id: string }
  | { kind: "base"; at: Cell }
  | { kind: "move"; id: string };

export type ReplySegment =
  | { kind: "text"; text: string }
  | { kind: "ref"; ref: Ref; label: string };

/** 返答のかたまり。opinion は、V4 の戦略と区別して見せる LLM の見立て */
export interface ReplyBlock {
  voice: "answer" | "opinion";
  segments: ReplySegment[];
}

/** 札にしてよい、エンジンが返した ID */
export interface RefSource {
  units: UnitData[];
  properties: PropertyData[];
  moves: Record<string, NamedMove>;
}

const OPEN = "<opinion>";
const CLOSE = "</opinion>";
const UNKNOWN = "（不明な参照）";

/** 届いている途中の、まだ閉じていない印を取り除きます。続きが届けば、正しい形で出ます。 */
const withoutPartialMark = (text: string): string => {
  const mark = text.lastIndexOf("[[");
  if (mark >= 0 && !text.includes("]]", mark)) return text.slice(0, mark);
  if (text.endsWith("[")) return text.slice(0, -1);
  const tag = text.lastIndexOf("<");
  const rest = tag >= 0 ? text.slice(tag) : "";
  return rest && [OPEN, CLOSE].some((name) => name !== rest && name.startsWith(rest))
    ? text.slice(0, tag)
    : text;
};

const parseRef = (body: string, source: RefSource): ReplySegment | null => {
  const colon = body.indexOf(":");
  const kind = body.slice(0, colon).trim();
  const id = body.slice(colon + 1).trim();
  if (colon < 0 || !id) return null;
  switch (kind) {
    case "unit": {
      const unit = source.units.find((candidate) => candidate.id === id);
      if (unit) return { kind: "ref", ref: { kind, id }, label: unitLabel(unit) };
      // 積み荷は盤面にいないので、運んでいる部隊の場所を示す
      for (const carrier of source.units) {
        const cargo = carrier.cargo?.find((loaded) => loaded.id === id);
        if (!cargo) continue;
        const label = `${unitName(cargo.type)}（${unitLabel(carrier)} に搭載中）`;
        return { kind: "ref", ref: { kind, id: carrier.id }, label };
      }
      return null;
    }
    case "base": {
      const [x, y] = id.split(",").map(Number);
      const property = propertyAt(source.properties, { x, y });
      return property
        ? { kind: "ref", ref: { kind, at: { x, y } }, label: propertyLabel(property) }
        : null;
    }
    case "move": {
      // 「constructor」のような、どのオブジェクトにもある名前を手と間違えない
      const move = Object.keys(source.moves).includes(id) ? source.moves[id] : undefined;
      return move ? { kind: "ref", ref: { kind, id }, label: move.label } : null;
    }
    default:
      return null;
  }
};

const parseSegments = (text: string, source: RefSource): ReplySegment[] => {
  const segments: ReplySegment[] = [];
  const add = (segment: ReplySegment) => {
    const last = segments[segments.length - 1];
    if (segment.kind === "text" && last?.kind === "text") last.text += segment.text;
    else if (segment.kind === "ref" || segment.text) segments.push(segment);
  };
  // 奇数番目が、印の中身
  text.split(/\[\[([^[\]]*)\]\]/).forEach((part, i) => {
    if (i % 2 === 0) add({ kind: "text", text: part });
    else add(parseRef(part, source) ?? { kind: "text", text: UNKNOWN });
  });
  return segments;
};

/** 返答を、画面に出すかたまりに分けます。`streaming` の間は、届きかけの印を出さずに待ちます。 */
export const parseReply = (text: string, source: RefSource, streaming: boolean): ReplyBlock[] => {
  const received = streaming ? withoutPartialMark(text) : text;
  let voice: ReplyBlock["voice"] = "answer";
  const blocks: ReplyBlock[] = [];
  for (const part of received.split(/(<\/?opinion>)/)) {
    if (part === OPEN) voice = "opinion";
    else if (part === CLOSE) voice = "answer";
    else if (part.trim()) blocks.push({ voice, segments: parseSegments(part.trim(), source) });
  }
  return blocks;
};

const refKey = (ref: Ref): string =>
  ref.kind === "base" ? `base:${ref.at.x},${ref.at.y}` : `${ref.kind}:${ref.id}`;

/** 返答が触れたものを、重複なく取り出します。 */
export const refsOf = (blocks: ReplyBlock[]): Ref[] => {
  const refs = blocks.flatMap(({ segments }) =>
    segments.flatMap((segment) => (segment.kind === "ref" ? [segment.ref] : [])),
  );
  return [...new Map(refs.map((ref) => [refKey(ref), ref])).values()];
};
