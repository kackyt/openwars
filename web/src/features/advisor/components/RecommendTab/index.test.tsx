import { act, fireEvent, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { useGameStore } from "../../../../store/gameStore";
import { useAdvisorStore } from "../../store/advisorStore";
import { smallMap } from "../../testing/fixtures";
import { resetAdvisor, settle, showScene } from "../../testing/game";
import { show } from "../../testing/render";
import { RecommendTab } from ".";

const [first, second] = smallMap.candidates;

describe("RecommendTab", () => {
  const advisor = () => useAdvisorStore.getState();
  /** 表記で始まる行。右端に結果が続くので、前方一致で探す */
  const row = (label: string) =>
    screen.getByRole("button", { name: (name) => name.includes(label) });

  beforeEach(async () => {
    resetAdvisor();
    showScene(smallMap);
    advisor().setOpen(true);
    await settle();
    await show(<RecommendTab />);
  });

  it("V4 の手と、エンジンが組み立てた理由を出す", () => {
    expect(screen.getByRole("heading", { name: `おすすめ: ${first.label}` })).toBeInTheDocument();
    expect(screen.getByText(first.reason?.summary ?? "")).toBeInTheDocument();
  });

  it("AI の名前や、点数の比べ方を画面に出さない", () => {
    // 点数の比べ方は「判断の記録」を開いたときだけ見せるので、その中と CSS を除いて調べる
    const shown = document.body.cloneNode(true) as HTMLElement;
    for (const hidden of shown.querySelectorAll('style, [role="region"]')) hidden.remove();
    expect(shown.textContent).not.toMatch(/V4|次点|総合点|記録なし/);
  });

  it("AI の内部の記録は出さない", () => {
    expect(screen.queryByText("判断の記録")).toBeNull();
  });

  it("候補をすべて並べる", () => {
    const list = screen.getByRole("list", { name: "候補" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(smallMap.candidates.length);
  });

  it("行に触れるとその手を示し、離すと戻り、押すと選んだままにする", async () => {
    fireEvent.mouseEnter(row(second.label));
    expect(advisor().hovered).toEqual({ kind: "move", move: second.move });
    fireEvent.mouseLeave(row(second.label));
    expect(advisor().hovered).toBeNull();

    fireEvent.click(row(second.label));
    await act(settle);
    expect(advisor().pinned).toEqual({ kind: "move", move: second.move });
    expect(screen.getByRole("heading", { name: `候補 2: ${second.label}` })).toBeInTheDocument();
    expect(row(second.label)).toHaveAttribute("aria-pressed", "true");

    fireEvent.click(row(second.label));
    expect(advisor().pinned).toBeNull();
  });

  it("V4 が選んでいない手に、V4 の理由があるように見せない", async () => {
    fireEvent.click(row(second.label));
    await act(settle);
    expect(screen.getByText("理由の説明があるのは、おすすめの手だけです。")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "判断の記録" })).toBeNull();
  });

  it("2 手に印を付けると、比較の表が出る", async () => {
    for (const { label } of [first, second]) {
      fireEvent.click(screen.getByRole("checkbox", { name: `${label}を比べる` }));
    }
    await act(settle);
    expect(screen.getByRole("table", { name: "手の比較" })).toBeInTheDocument();
  });

  it("部隊を操作している途中は、比較を始められない", () => {
    const box = screen.getByRole("checkbox", { name: `${first.label}を比べる` });
    expect(box).toBeEnabled();
    act(() => useGameStore.setState({ interactionState: "unit_selected" }));
    expect(box).toBeDisabled();
  });

  it("撃破できる攻撃と、できる占領も並べる", () => {
    const list = screen.getByRole("list", { name: "ほかにできる攻撃と占領" });
    const { kills, captures } = smallMap.analysis;
    const rows = within(list).getAllByRole("listitem");
    expect(rows.length).toBeGreaterThan(0);
    expect(rows.length).toBeLessThanOrEqual(kills.length + captures.length);
  });
});
