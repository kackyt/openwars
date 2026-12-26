import { fireEvent, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { smallMap } from "../../testing/fixtures";
import { show } from "../../testing/render";
import type { DecisionReason } from "../../types";
import { DecisionRecord } from ".";

const reason = smallMap.candidates[0].reason as DecisionReason;

describe("DecisionRecord", () => {
  const open = () => fireEvent.click(screen.getByRole("button", { name: "判断の記録" }));

  it("開くと、比べた手と決め手を、エンジンの記録のまま出す", async () => {
    await show(<DecisionRecord reason={reason} />);
    open();
    for (const option of reason.detail?.options ?? []) {
      expect(screen.getAllByText(option.label).length).toBeGreaterThan(0);
    }
    expect(screen.getByText("1 位の手")).toBeInTheDocument();
  });

  it("点数には、勝率でないことを添える", async () => {
    await show(<DecisionRecord reason={{ ...reason, score: 1234 }} />);
    open();
    expect(screen.getByText(/1234/).textContent).toContain("勝率ではありません");
  });

  it("作戦の完了予定の手番を出さない", async () => {
    const operation = {
      purpose: "首都の攻略",
      anchor: { x: 3, y: 10 },
      planned_completion_turn: 77,
      continued: true,
    };
    const { container } = await show(<DecisionRecord reason={{ ...reason, operation }} />);
    open();
    expect(screen.getByText(/首都の攻略/)).toBeInTheDocument();
    expect(container.textContent).not.toContain("77");
  });

  it("記録がなければ「記録なし」と出す", async () => {
    await show(
      <DecisionRecord
        reason={{
          ...reason,
          recorded: false,
          detail_recorded: false,
          detail: null,
          summary: "記録なし",
          detail_summary: "詳しい理由の記録なし",
          mission: null,
          operation: null,
          layer: null,
          priority: null,
          score: null,
        }}
      />,
    );
    open();
    expect(screen.getByText("詳しい理由の記録なし")).toBeInTheDocument();
  });
});
