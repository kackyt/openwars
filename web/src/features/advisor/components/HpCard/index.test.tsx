import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { smallMap } from "../../testing/fixtures";
import { show } from "../../testing/render";
import type { HpChange } from "../../types";
import { HpCard } from ".";

const change = (before: number, min: number, max: number): HpChange => {
  const value = (display: number) => ({ raw: display * 10, display });
  return {
    before: value(before),
    after_min: value(min),
    after_expected: value(min),
    after_max: value(max),
  };
};

describe("HpCard", () => {
  const unit = smallMap.units[0];

  it("HP の変化と、G に直した損害を出す", async () => {
    await show(<HpCard side="敵" unit={unit} change={change(10, 4, 5)} loss={1250} />);
    expect(screen.getByText("10 → 4〜5")).toBeInTheDocument();
    expect(screen.getByText("損害 約 1,250G")).toBeInTheDocument();
  });

  it("10 個の目盛りを、確実に残る分、乱数しだいの分、なくなる分に分ける", async () => {
    await show(<HpCard side="敵" unit={unit} change={change(10, 4, 5)} loss={1250} />);
    const cells = within(screen.getByTestId("hp-cells")).getAllByTestId(/^hp-/);
    expect(cells.map((cell) => cell.dataset.testid)).toEqual([
      ...Array(4).fill("hp-left"),
      "hp-maybe",
      ...Array(5).fill("hp-lost"),
    ]);
  });

  it("減らなければ「損害なし」と出す", async () => {
    await show(<HpCard side="自軍" unit={unit} change={change(10, 10, 10)} loss={0} />);
    expect(screen.getByText("損害なし")).toBeInTheDocument();
  });
});
