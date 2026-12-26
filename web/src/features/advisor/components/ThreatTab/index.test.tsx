import { fireEvent, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { useAdvisorStore } from "../../store/advisorStore";
import { smallMap } from "../../testing/fixtures";
import { type FakeEngine, resetAdvisor, settle, showScene } from "../../testing/game";
import { show } from "../../testing/render";
import type { BoardAnalysis } from "../../types";
import { ThreatTab } from ".";

describe("ThreatTab", () => {
  let engine: FakeEngine;
  const advisor = () => useAdvisorStore.getState();
  const { analysis } = smallMap;
  const lost = analysis.unit_threats.filter(({ predicted_loss }) => predicted_loss);
  const safe = analysis.unit_threats.filter(({ predicted_loss }) => !predicted_loss);
  const open = async (value: BoardAnalysis = analysis) => {
    engine.advisorAnalyze.mockResolvedValue({ analysis: value });
    advisor().setTab("threat");
    advisor().setOpen(true);
    await settle();
    await show(<ThreatTab />);
  };
  const rowsOf = (name: string) =>
    within(screen.getByRole("list", { name })).getAllByRole("listitem");

  beforeEach(() => {
    resetAdvisor();
    engine = showScene(smallMap);
  });

  it("倒されそうな部隊と、倒されにくい部隊を分けて並べる", async () => {
    await open();
    expect(rowsOf("倒されそうな部隊")).toHaveLength(lost.length);
    expect(rowsOf("攻撃は届くが、倒されにくい部隊")).toHaveLength(safe.length);
  });

  it("行に、倒すのに必要な敵の数と、一番痛い 1 発の HP を出す", async () => {
    await open();
    const [row] = rowsOf("倒されそうな部隊");
    expect(row).toHaveTextContent(`敵 ${lost[0].attackers_to_kill} 部隊で倒される`);
    expect(row).toHaveTextContent(`HP ${lost[0].hardest_hit.before.display} →`);
  });

  it("全員でも倒せない部隊は、そのとおりに書く", async () => {
    await open({
      ...analysis,
      unit_threats: [{ ...safe[0], attackers_to_kill: null, predicted_loss: false }],
    });
    expect(rowsOf("攻撃は届くが、倒されにくい部隊")[0]).toHaveTextContent("全部に攻撃されても残る");
    expect(screen.getByText("倒されそうな部隊はありません")).toBeInTheDocument();
  });

  it("行を押すと部隊を選ぶ", async () => {
    await open();
    fireEvent.click(within(rowsOf("倒されそうな部隊")[0]).getByRole("button"));
    expect(advisor().pinned).toEqual({ kind: "unit", id: lost[0].unit });
  });

  it("輪郭と塗りつぶしを切り替えられる", async () => {
    await open();
    expect(advisor().threatStyle).toBe("outline");
    fireEvent.click(screen.getByRole("radio", { name: "塗りつぶし" }));
    expect(advisor().threatStyle).toBe("fill");
  });

  it("今の盤面のまま手番を終えた場合の予測だと書く", async () => {
    await open();
    expect(screen.getByText(analysis.assumptions[0])).toBeInTheDocument();
  });
});
