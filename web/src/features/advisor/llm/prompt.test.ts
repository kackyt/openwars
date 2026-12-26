import { describe, expect, it } from "vitest";
import { systemPrompt } from "./prompt";

describe("systemPrompt", () => {
  it.each([true, false])("tool 対応が %s でも、必須の指示がすべて入っている", (toolSupport) => {
    const prompt = systemPrompt(toolSupport);
    // 設計書 7.5 の 11 項目
    for (const text of [
      /日本語で.*2〜3 文/,
      /\[\[unit:ID\]\]/,
      /\[\[base:x,y\]\]/,
      /\[\[move:ID\]\]/,
      /HP の変化/,
      /「V4」.*出さない/,
      /記録なし/,
      /数値から言える補足/,
      /僅差/,
      /自分で計算しない/,
      /勝率/,
      /倒されそう.*目安/,
      // 戦闘ルール 3 点
      /撃破する攻撃にも反撃は来る/,
      /間接攻撃には反撃がない/,
      /基礎ダメージ ＋ 0〜10/,
      // 見立て
      /<opinion>/,
      /おすすめの一覧にはない拠点/,
    ]) {
      expect(prompt).toMatch(text);
    }
  });

  it("tool があるときだけ、tool の使い方を書く", () => {
    expect(systemPrompt(true)).toContain("offer_choices");
    expect(systemPrompt(false)).not.toContain("offer_choices");
  });
});
