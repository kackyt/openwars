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
      /手は実行できません/,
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
    expect(prompt).toMatch(/評価値や点差は数字で示さず/);
    expect(prompt).toMatch(/detail\.close.*僅差/);
    expect(prompt).toContain("detail がない場合");
    expect(prompt).toMatch(/reason\.production.*operation.*slot.*detail\.need/);
    expect(prompt).toMatch(/need\.capture.*targets.*captures.*mission_target/);
    expect(prompt).toMatch(/turns_to_complete.*この手番を含む/);
    expect(prompt).toMatch(/captures.*units.*own.*最短の占領完了見込み/);
    expect(prompt).toMatch(/kill.*certain.*possible/);
    expect(prompt).toMatch(/counter.*received.*反撃.*exposure/);
  });

  it.each([true, false])("被害数の質問と防御の相談を区別する (tool=%s)", (tools) => {
    const prompt = systemPrompt(tools);
    expect(prompt).toMatch(/被害数だけ.*predicted_losses.*目安.*手は提案しません/);
    expect(prompt).toMatch(
      /防ぎ方.*retreats.*各部隊.*\[\[move:ID\]\].*攻撃範囲外.*new_losses_after_retreats.*1 手ごとに危険を再確認/,
    );
    expect(prompt).toMatch(/退避手がない.*attacks_on_threats.*無関係な占領/);
    expect(prompt).toContain("全軍の被害数を再計算したことにはなりません");
    if (tools) expect(prompt).toContain("被害数だけなら get_board_analysis だけ");
  });

  it.each([true, false])("tool 対応が %s でも生産の判断材料と次の行動を伝える", (tools) => {
    const prompt = systemPrompt(tools);
    expect(prompt).toContain("不足だけを買う理由にしません");
    expect(prompt).toMatch(/own\.unit.*acted.*既存部隊.*増産.*次に試す行動/);
  });

  it.each([true, false])("tool 対応が %s でも施設に止まる価値を兵種と所有者で判断する", (tools) => {
    const prompt = systemPrompt(tools);
    expect(prompt).toMatch(
      /都市・空港・港に止まる.*占領できない部隊.*所有者.*兵種.*地形防御.*補給.*前進/,
    );
    expect(prompt).toMatch(/自軍の手番開始時.*自軍施設.*地上部隊は都市.*航空機は空港.*艦船は港/);
    expect(prompt).toMatch(/資金.*最大20HP（表示で2）.*弾薬・燃料.*補給のみ/);
    expect(prompt).toContain("中立・敵施設では回復・補給なし");
    expect(prompt).toMatch(/地形防御.*地上部隊は都市.*艦船は港で有効.*航空機は空港でも無効/);
    expect(prompt).toMatch(/航空機は空港外.*艦船は港外.*更新前から0.*所有者を問わず日次消費なし/);
  });

  it.each([true, false])("進路の増援と要所の現況を区別する (tool=%s)", (tools) => {
    const prompt = systemPrompt(tools);
    expect(prompt).toMatch(/routes.*reinforce_for.*増援先.*座標/);
    expect(prompt).toMatch(/radius.*own_units.*enemy_units.*首都の守備隊/);
    expect(prompt).toMatch(/highest_demand.*主攻.*防衛.*推測せず/);
    if (tools) expect(prompt).toContain("進路の比較には get_strategy");
  });

  it("長くなりすぎない。兵種の性能と相性は、必要なときに調べさせる", () => {
    expect(systemPrompt(true).length).toBeLessThanOrEqual(4000);
    expect(systemPrompt(true)).toContain("get_unit_info");
  });

  it("tool があるときだけ、tool の使い方を書く", () => {
    expect(systemPrompt(false)).not.toContain("offer_choices");
    expect(systemPrompt(false)).not.toContain("get_unit_info");
  });
});
