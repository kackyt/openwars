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

  const showScores = (scores: (number | null)[]) =>
    act(() =>
      useAdvisorStore.setState({
        candidates: {
          ...advisor().candidates,
          value: scores.map((score, i) => ({ ...smallMap.candidates[i], score })),
        },
      }),
    );

  /** 候補の表の、見出し `name` の列の文字。見出しがなければ null */
  const column = (name: string) => {
    const table = screen.getByRole("table", { name: "候補" });
    const heads = within(table).getAllByRole("columnheader");
    const index = heads.findIndex(({ textContent }) => textContent === name);
    if (index < 0) return null;
    const [, ...rows] = within(table).getAllByRole("row");
    return rows.map((item) => within(item).getAllByRole("cell")[index].textContent);
  };

  it("評価の列に、並んだ候補で合計 100 に分けた値を出す", () => {
    showScores([306958, 306291, 294825, 294425, 294425]);
    expect(column("評価")).toEqual(["50", "48", "2", "0", "0"]);
    expect(document.body).not.toHaveTextContent("306,958");
    expect(screen.getByText(/合計 100/)).toBeInTheDocument();
  });

  it("作戦で決めた手でも、採点のあるほかの手は、その中で合計 100 に分けて並べる", () => {
    showScores([null, 306958, 306291, 294825]);
    expect(column("行動")).toEqual(smallMap.candidates.slice(0, 4).map(({ label }) => label));
    expect(column("評価")).toEqual(["作戦", "51", "49", "0"]);
  });

  it("採点せずに選ばれた手は「作戦」と示し、触れると意図を出す", async () => {
    showScores([null]);
    expect(column("評価")).toEqual(["作戦"]);
    expect(screen.queryByText(/合計 100/)).toBeNull();
    expect(screen.queryByRole("tooltip")).toBeNull();
    fireEvent.mouseEnter(screen.getByText("作戦"));
    expect(await screen.findByRole("tooltip")).toHaveTextContent(first.reason?.summary ?? "");
  });

  it("結果の列は、結果のある手がなければ出さない", () => {
    showScores([null, null]);
    expect(column("結果")?.[0]).toMatch(/^敵 HP\d+ → /);
    const facts = { ...first.facts, combat: null, capture: null };
    act(() =>
      useAdvisorStore.setState({
        candidates: { ...advisor().candidates, value: [{ ...first, facts }] },
      }),
    );
    expect(column("結果")).toBeNull();
  });

  it("おすすめの手の説明は、触れなくても読める。作戦で決めた手は、そうと分かる見出しにする", () => {
    showScores([null, null]);
    const plan = screen.getByRole("note", { name: "作戦の意図" });
    expect(plan).toHaveTextContent(first.reason?.summary ?? "");
    showScores([200, 100]);
    expect(screen.queryByRole("note", { name: "作戦の意図" })).toBeNull();
    const why = screen.getByRole("note", { name: "おすすめの理由" });
    expect(why).toHaveTextContent(first.reason?.summary ?? "");
  });

  it("採点で選ばれた手と、意図の記録がない手には「作戦」と出さない", () => {
    showScores([200, 100]);
    expect(screen.queryByText("作戦")).toBeNull();
    const { reason } = first;
    if (!reason) throw new Error();
    act(() =>
      useAdvisorStore.setState({
        candidates: {
          ...advisor().candidates,
          value: [{ ...first, score: null, reason: { ...reason, recorded: false } }],
        },
      }),
    );
    expect(screen.queryByText("作戦")).toBeNull();
  });

  it("採点で比べた候補は、すべて並べる", () => {
    showScores([5, 4, 3, 2, 1]);
    expect(column("行動")).toEqual(smallMap.candidates.map(({ label }) => label));
  });

  it("行に触れるとその手を示し、離すと戻り、押すと選んだままにする", async () => {
    showScores([200, 100]);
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

  it("おすすめでない手を選んだときは、理由の欄を出さない", async () => {
    showScores([200, 100]);
    expect(screen.getByRole("note")).toBeInTheDocument();
    fireEvent.click(row(second.label));
    await act(settle);
    expect(screen.queryByRole("note")).toBeNull();
    expect(screen.queryByText(/理由の説明/)).toBeNull();
  });

  it("2 手に印を付けると、比較の表が出る", async () => {
    showScores([200, 100]);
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
