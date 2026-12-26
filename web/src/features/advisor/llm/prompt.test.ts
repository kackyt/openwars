import { describe, expect, it } from "vitest";
import { systemPrompt } from "./prompt";

describe("systemPrompt", () => {
  it.each([true, false])("tool 対応が %s でも、必要な指示が入っている", (toolSupport) => {
    const prompt = systemPrompt(toolSupport);
    for (const text of [
      /次に何をすればよいか/,
      /そのまま読み上げない/,
      /\[\[unit:ID\]\]/,
      /\[\[base:x,y\]\]/,
      /\[\[move:ID\]\]/,
      /<opinion>/,
      /作り話をしない/,
      // ルール
      /首都を占領する/,
      /HP×10/,
      /首都 4000/,
      /3 マス以内/,
      /撃破する攻撃にも反撃は来る/,
      /間接攻撃には反撃がない/,
      /そこで止まる/,
      /燃料/,
    ]) {
      expect(prompt).toMatch(text);
    }
  });

  it.each([true, false])("tool 対応が %s でも手の理由と結果を区別する", (toolSupport) => {
    const prompt = systemPrompt(toolSupport);
    expect(prompt).toMatch(/最初の文.*\[\[move:ID\]\].*move_id/);
    // 先頭の手と比較した次点が、画面の 2 番目の手とは限らない。
    expect(prompt).toMatch(/次点.*detail\.options/);
    expect(prompt).toMatch(/総合点.*parts/);
    expect(prompt).toContain("detail がない場合");
    expect(prompt).toMatch(/reason\.production.*operation.*slot.*detail\.need/);
    expect(prompt).toMatch(/need\.capture.*targets.*captures.*mission_target/);
    expect(prompt).toMatch(/turns_to_complete.*この手番を含む/);
    expect(prompt).toMatch(/captures.*units.*own.*最短の占領完了見込み/);
    expect(prompt).toMatch(/kill.*certain.*possible/);
    expect(prompt).toMatch(/counter.*received.*反撃.*exposure/);
  });

  it.each([true, false])("tool 対応が %s でも生産の判断材料と次の行動を伝える", (tools) => {
    const prompt = systemPrompt(tools);
    expect(prompt).toContain("不足だけを買う理由にしません");
    expect(prompt).toMatch(/own\.unit.*acted.*既存部隊.*増産.*次に試す行動/);
  });

  it("長くなりすぎない。兵種の性能と相性は、必要なときに調べさせる", () => {
    expect(systemPrompt(true).length).toBeLessThan(2500);
    expect(systemPrompt(true)).toContain("get_unit_info");
  });

  it("tool があるときだけ、tool の使い方を書く", () => {
    expect(systemPrompt(false)).not.toContain("offer_choices");
    expect(systemPrompt(false)).not.toContain("get_unit_info");
  });
});
