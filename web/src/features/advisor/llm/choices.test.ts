import { describe, expect, it } from "vitest";
import { acceptChoices, type Choice, defaultChoices } from "./choices";

const known = new Set(["3:0", "3:1"]);
const fallback: Choice[] = [
  { kind: "question", label: "定型 1", prompt: "定型 1" },
  { kind: "question", label: "定型 2", prompt: "定型 2" },
];
const accept = (choices: unknown) => acceptChoices({ choices }, known, fallback);

describe("acceptChoices", () => {
  it("質問、比較、表示の 3 種類を受け取る", () => {
    const choices = accept([
      { kind: "question", label: "危険は？", prompt: "この手の危険は？" },
      { kind: "compare", label: "2 つを比べる", move_ids: ["3:0", "3:1"] },
      { kind: "show", label: "候補を見る", tab: "recommend", move_id: "3:1" },
      { kind: "show", label: "戦略を見る", tab: "strategy" },
    ]);
    expect(choices).toEqual([
      { kind: "question", label: "危険は？", prompt: "この手の危険は？" },
      { kind: "compare", label: "2 つを比べる", moveIds: ["3:0", "3:1"] },
      { kind: "show", label: "候補を見る", tab: "recommend", moveId: "3:1" },
      { kind: "show", label: "戦略を見る", tab: "strategy", moveId: null },
    ]);
  });

  it("なくなった欄や、知らない欄を見せる選択肢は捨てる", () => {
    expect(accept([{ kind: "show", label: "脅威を見る", tab: "threat" }])).toEqual(fallback);
  });

  it("質問の本文がなければ、表示する文で尋ねる", () => {
    expect(accept([{ kind: "question", label: "なぜ？" }, fallback[0]])[0]).toEqual({
      kind: "question",
      label: "なぜ？",
      prompt: "なぜ？",
    });
  });

  it("知らない番号の手を含む選択肢を捨て、2 個に満たなければ定型で補う", () => {
    expect(
      accept([
        { kind: "compare", label: "比べる", move_ids: ["3:0", "9:9"] },
        { kind: "show", label: "見る", tab: "recommend", move_id: "9:9" },
        { kind: "question", label: "残る質問", prompt: "残る質問" },
      ]),
    ).toEqual([{ kind: "question", label: "残る質問", prompt: "残る質問" }, fallback[0]]);
  });

  it("4 個を超えた分は出さない", () => {
    const many = Array.from({ length: 6 }, (_, i) => ({ kind: "question", label: `質問 ${i}` }));
    expect(accept(many)).toHaveLength(4);
  });

  it("同じ文の選択肢は、1 つにまとめる", () => {
    const same = { kind: "question", label: "同じ" };
    expect(accept([same, same])).toEqual([
      { kind: "question", label: "同じ", prompt: "同じ" },
      fallback[0],
    ]);
  });

  it.each([
    [undefined],
    [null],
    ["文字"],
    [[null, 3, {}]],
    [[{ kind: "execute", label: "打つ" }]],
  ])("形が違う %j は、定型の選択肢にする", (broken) => {
    expect(accept(broken)).toEqual(fallback);
    expect(acceptChoices(broken, known, fallback)).toEqual(fallback);
  });
});

describe("defaultChoices", () => {
  it("どの欄と対象でも、2 個以上 4 個以下を、重複なく出す", () => {
    const targets = [
      null,
      { kind: "move", move: { kind: "end_turn" } },
      { kind: "capture", at: { x: 1, y: 1 } },
      { kind: "defense", at: { x: 1, y: 1 } },
      { kind: "unit", id: "1" },
    ] as const;
    for (const tab of ["recommend", "strategy"] as const) {
      for (const target of targets) {
        const labels = defaultChoices(tab, target).map(({ label }) => label);
        expect(labels.length).toBeGreaterThanOrEqual(2);
        expect(labels.length).toBeLessThanOrEqual(4);
        expect(new Set(labels).size).toBe(labels.length);
      }
    }
  });

  it("対象を選ぶと、その対象についての質問に変わる", () => {
    const labels = (target: Parameters<typeof defaultChoices>[1]) =>
      defaultChoices("strategy", target).map(({ label }) => label);
    expect(labels({ kind: "capture", at: { x: 1, y: 1 } })).toContain("ここを取る利点は？");
    expect(labels(null)).not.toContain("ここを取る利点は？");
  });

  it("定型の質問に、AI の名前を出さない", () => {
    const targets = [
      null,
      { kind: "capture", at: { x: 1, y: 1 } },
      { kind: "move", move: { kind: "end_turn" } },
    ] as const;
    const all = (["recommend", "strategy"] as const).flatMap((tab) =>
      targets.map((target) => defaultChoices(tab, target)),
    );
    expect(JSON.stringify(all)).not.toMatch(/V4/);
  });

  it("計画にない拠点も選べるので、V4 が取ると決めた聞き方をしない", () => {
    const texts = defaultChoices("strategy", { kind: "capture", at: { x: 1, y: 1 } });
    expect(JSON.stringify(texts)).not.toMatch(/なぜここを取る/);
  });
});
