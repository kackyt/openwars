import { act, fireEvent, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { useAdvisorStore } from "../../store/advisorStore";
import { smallMap } from "../../testing/fixtures";
import { type FakeEngine, resetAdvisor, settle, showScene } from "../../testing/game";
import { show } from "../../testing/render";
import type { Strategy } from "../../types";
import { StrategyTab } from ".";

const none = { status: "none", note: "計画なし" } as const;

describe("StrategyTab", () => {
  let engine: FakeEngine;
  const advisor = () => useAdvisorStore.getState();
  const open = async (strategy: Strategy = smallMap.strategy) => {
    engine.advisorStrategy.mockResolvedValue({ strategy });
    advisor().setTab("strategy");
    advisor().setOpen(true);
    await settle();
    await show(<StrategyTab />);
  };
  const rowsOf = (name: string) =>
    within(screen.getByRole("list", { name })).getAllByRole("listitem");

  beforeEach(() => {
    resetAdvisor();
    engine = showScene(smallMap);
  });

  it("両軍の収入、拠点、戦力を並べる", async () => {
    await open();
    const table = screen.getByRole("table", { name: "形勢" });
    const { own, enemy } = smallMap.analysis;
    const income = within(table).getByRole("row", { name: /収入/ });
    expect(income).toHaveTextContent(`${own.income.toLocaleString("ja-JP")}G`);
    expect(income).toHaveTextContent(`${enemy.income.toLocaleString("ja-JP")}G`);
  });

  it("V4 の計画にある拠点と、計画にない拠点を、別の見出しに分ける", async () => {
    await open();
    const { captures, defenses, other_captures, other_threats } = smallMap.strategy;
    if (captures.status !== "planned" || defenses.status !== "planned") throw new Error();
    expect(rowsOf("V4 が取る拠点")).toHaveLength(captures.value.length);
    expect(rowsOf("V4 が守る拠点")).toHaveLength(defenses.value.length);
    expect(rowsOf("V4 の計画にはない拠点")).toHaveLength(
      other_captures.length + other_threats.length,
    );
  });

  it("計画がない項目は「計画なし」と出す", async () => {
    await open({
      ...smallMap.strategy,
      victory: none,
      operations: none,
      captures: none,
      defenses: none,
      production: none,
    });
    expect(screen.getAllByText("計画なし").length).toBeGreaterThanOrEqual(4);
    expect(screen.queryByRole("list", { name: "V4 が取る拠点" })).toBeNull();
  });

  it("行を押すと拠点を選び、触れると強調する", async () => {
    await open();
    const { captures } = smallMap.strategy;
    if (captures.status !== "planned") throw new Error();
    const [row] = rowsOf("V4 が取る拠点").map((item) => within(item).getByRole("button"));
    const target = { kind: "capture", at: captures.value[0].at };
    fireEvent.mouseEnter(row);
    expect(advisor().hovered).toEqual(target);
    fireEvent.click(row);
    expect(advisor().pinned).toEqual(target);
  });

  it("マップに出す種類を切り替えられる", async () => {
    await open();
    fireEvent.click(screen.getByRole("button", { name: "取る", pressed: true }));
    expect(advisor().strategyLayers).toEqual({
      take: false,
      hold: true,
      make: true,
      advance: true,
    });
    expect(screen.getByRole("button", { name: "取る", pressed: false })).toBeInTheDocument();
  });

  it("前提と、購入が見込みであることを出す", async () => {
    await open();
    const { production, assumptions } = smallMap.strategy;
    if (production.status !== "planned") throw new Error();
    expect(screen.getByText(assumptions[0])).toBeInTheDocument();
    if (production.value.basis === "estimate") {
      expect(screen.getByRole("heading", { name: /今回作る部隊（見込み）/ })).toBeInTheDocument();
    }
  });

  it("勝利予定や、首都の攻略の完了予定を出さない", async () => {
    await open();
    await act(settle);
    expect(document.body.textContent).not.toMatch(/勝利予定|完了予定/);
  });
});
