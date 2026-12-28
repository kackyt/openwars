import { describe, expect, it } from "vitest";
import { unitLabel } from "../labels";
import { smallMap } from "../testing/fixtures";
import { parseReply, type RefSource, refsOf } from "./reply";

const [unit] = smallMap.units;
const [property] = smallMap.properties;
const [candidate] = smallMap.candidates;
const source: RefSource = {
  units: smallMap.units,
  properties: smallMap.properties,
  moves: { [candidate.move_id]: { ...candidate } },
};
const parse = (text: string, streaming = false) => parseReply(text, source, streaming);
/** 札を〔〕で囲んで、1 つの文にする */
const flat = (text: string, streaming = false) =>
  parse(text, streaming)
    .flatMap(({ segments }) => segments.map((s) => (s.kind === "text" ? s.text : `〔${s.label}〕`)))
    .join("");

describe("parseReply", () => {
  it("部隊、拠点、手の ID を、名前の付いた札にする", () => {
    const text = `[[unit:${unit.id}]] が [[base:${property.x},${property.y}]] へ。[[move:${candidate.move_id}]]`;
    const refs = refsOf(parse(text));
    expect(refs).toEqual([
      { kind: "unit", id: unit.id },
      { kind: "base", at: { x: property.x, y: property.y } },
      { kind: "move", id: candidate.move_id },
    ]);
    expect(flat(text)).toContain(`(${unit.x},${unit.y})〕 が 〔`);
    expect(flat(text)).toContain(`〔${candidate.label}〕`);
  });

  it("積み荷は、運んでいる部隊の場所を示す札にする", () => {
    const [carrier, ...others] = smallMap.units;
    const units = [{ ...carrier, cargo: [{ id: "900", type: "infantry" }] }, ...others];
    const blocks = parseReply("[[unit:900]]", { ...source, units }, false);
    expect(refsOf(blocks)).toEqual([{ kind: "unit", id: carrier.id }]);
    expect(blocks[0].segments[0]).toMatchObject({
      label: `軽歩兵（${unitLabel(carrier)} に搭載中）`,
    });
  });

  it("ID の周りの空白は無視する", () => {
    expect(
      refsOf(parse(`[[ unit: ${unit.id} ]][[base: ${property.x} , ${property.y}]]`)),
    ).toHaveLength(2);
  });

  it.each([
    ["知らない部隊", "[[unit:999]]"],
    ["別の盤面の手", "[[move:0:0x]]"],
    ["どのオブジェクトにもある名前", "[[move:constructor]]"],
    ["拠点でないマス", "[[base:-1,-1]]"],
    ["壊れた座標", "[[base:a,b]]"],
    ["知らない種類", "[[city:1,1]]"],
    ["中身がない", "[[unit:]]"],
  ])("%sは札にせず、文字で示す", (_, text) => {
    expect(refsOf(parse(`前${text}後`))).toEqual([]);
    expect(flat(`前${text}後`)).toBe("前（不明な参照）後");
  });

  it("届いている途中の、閉じていない印は出さずに待つ", () => {
    const full = `見て [[unit:${unit.id}]] です`;
    for (let end = 1; end <= full.length; end++) {
      expect(flat(full.slice(0, end), true)).not.toMatch(/\[|unit|不明/);
    }
    for (const partial of ["説明<", "説明<opin", "説明<opinion>見立て</opi"]) {
      expect(flat(partial, true)).not.toMatch(/[<>]|opi/);
    }
  });

  it("最後まで閉じない印は、そのままの文字で出す", () => {
    expect(flat("終わり [[unit:1")).toBe("終わり [[unit:1");
    expect(flat("3 < 5 です")).toBe("3 < 5 です");
  });

  it("見立てを、V4 の説明と分ける", () => {
    const blocks = parse(
      "V4 は都市を狙います。<opinion>守りが薄いと思います。</opinion>以上です。",
    );
    expect(blocks.map(({ voice }) => voice)).toEqual(["answer", "opinion", "answer"]);
    expect(blocks[1].segments).toEqual([{ kind: "text", text: "守りが薄いと思います。" }]);
  });

  it("閉じ忘れた見立ては、終わりまでを見立てとする", () => {
    const blocks = parse("説明。<opinion>見立てです。");
    expect(blocks.map(({ voice }) => voice)).toEqual(["answer", "opinion"]);
  });

  it("見立ての中の札も使える", () => {
    const [block] = parse(`<opinion>[[unit:${unit.id}]] が危険です。</opinion>`);
    expect(block.voice).toBe("opinion");
    expect(refsOf([block])).toHaveLength(1);
  });

  it("空の返答は、何も返さない", () => {
    expect(parse("")).toEqual([]);
    expect(parse("  \n ")).toEqual([]);
  });

  it("同じ札が何度出ても、触れたものは 1 つと数える", () => {
    expect(refsOf(parse(`[[unit:${unit.id}]][[unit:${unit.id}]]`))).toHaveLength(1);
  });
});
