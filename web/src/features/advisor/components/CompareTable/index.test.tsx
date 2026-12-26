import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { smallMap } from "../../testing/fixtures";
import { show } from "../../testing/render";
import type { ComparedMove } from "../../types";
import { CompareTable } from ".";

const [first, second] = smallMap.comparison;
const illegal: ComparedMove = {
  move_id: null,
  label: "軽戦車 (1,1) → (9,9) 待機",
  facts: null,
  illegal: "out_of_move_range",
  candidate_rank: null,
};

describe("CompareTable", () => {
  const cellsOf = (name: string) =>
    within(screen.getByRole("row", { name: new RegExp(name) }))
      .getAllByRole("cell")
      .map((cell) => cell.textContent);

  it("手を列に並べ、V4 の順位を出す。一覧にない手は候補外とする", async () => {
    await show(<CompareTable moves={[first, { ...second, candidate_rank: null }]} />);
    for (const { label } of [first, second]) {
      expect(screen.getByRole("columnheader", { name: label })).toBeInTheDocument();
    }
    expect(cellsOf("V4 の順位")).toEqual(["1 位", "候補外"]);
  });

  it("どの手にも関係のない項目の行は出さない", async () => {
    await show(<CompareTable moves={[first, second]} />);
    expect(screen.queryByRole("row", { name: /費用/ })).toBeNull();
    expect(screen.getByRole("row", { name: /撃破の見込み/ })).toBeInTheDocument();
  });

  it("次の敵手番の項目は、見積もりと分かるようにする", async () => {
    await show(<CompareTable moves={[first, second]} />);
    expect(screen.getAllByText(/見積もり/).length).toBeGreaterThan(0);
  });

  it("合法でない手は、理由だけを出す", async () => {
    await show(<CompareTable moves={[first, illegal]} />);
    expect(screen.getByText("移動範囲の外です")).toBeInTheDocument();
    expect(cellsOf("V4 の順位")).toEqual(["1 位"]);
  });

  it("すべて合法でなくても表示できる", async () => {
    await show(<CompareTable moves={[illegal, illegal]} />);
    expect(screen.getAllByText("移動範囲の外です")).toHaveLength(2);
  });
});
