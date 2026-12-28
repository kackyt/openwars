import { act, fireEvent, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { useGameStore } from "../../../../store/gameStore";
import { startAdvisorSync, useAdvisorStore } from "../../store/advisorStore";
import { type DelegatedMove, useExecutionStore } from "../../store/executionStore";
import { smallMap } from "../../testing/fixtures";
import {
  type FakeEngine,
  FIRST_VERSION,
  resetAdvisor,
  settle,
  showScene,
} from "../../testing/game";
import { show } from "../../testing/render";
import { RecommendTab } from ".";

const [first, second] = smallMap.candidates;

describe("RecommendTab", () => {
  let engine: FakeEngine;
  const advisor = () => useAdvisorStore.getState();
  /** 手を選ぶ行のボタン。同じ行の実行のボタンは除く */
  const row = (label: string) =>
    screen.getByRole("button", {
      name: (name) => name.includes(label) && !name.endsWith("を実行する"),
    });

  beforeEach(async () => {
    resetAdvisor();
    engine = showScene(smallMap);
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

  /** 候補の表に並んだ手の表記。同じ列にある実行のボタンは除く */
  const moves = () => {
    const table = within(screen.getByRole("table", { name: "候補" }));
    return table
      .getAllByRole("button")
      .filter((button) => button.hasAttribute("aria-pressed"))
      .map(({ textContent }) => textContent);
  };

  it("評価の列に、並んだ候補で合計 100 に分けた値を出す", () => {
    showScores([306958, 306291, 294825, 294425, 294425]);
    expect(column("評価")).toEqual(["50", "48", "2", "0", "0"]);
    expect(document.body).not.toHaveTextContent("306,958");
    expect(screen.getByText(/合計 100/)).toBeInTheDocument();
  });

  it("作戦で決めた手でも、採点のあるほかの手は、その中で合計 100 に分けて並べる", () => {
    showScores([null, 306958, 306291, 294825]);
    expect(moves()).toEqual(smallMap.candidates.slice(0, 4).map(({ label }) => label));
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
    expect(moves()).toEqual(smallMap.candidates.map(({ label }) => label));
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

  const executed = () => engine.advisorExecute.mock.calls.map(([request]) => request);
  const executeButton = ({ label } = first) =>
    screen.getByRole("button", { name: `${label}を実行する` });
  const delegateButton = () => screen.queryByRole("button", { name: "この手番は任せる" });

  it("候補の行の「実行する」で、選んでいる手によらず、その行の手を打つ", async () => {
    act(() => advisor().pin({ kind: "move", move: first.move }));
    fireEvent.click(executeButton(second));
    await act(settle);
    expect(executed()).toEqual([{ move: second.move, board_version: FIRST_VERSION }]);
  });

  it("実行のボタンは手の行だけに置く。押しても、行の選択と比較の印は変わらない", async () => {
    const table = screen.getByRole("table", { name: "候補" });
    const buttons = screen.getAllByRole("button", { name: /を実行する$/ });
    const others = screen.getByRole("list", { name: "ほかにできる攻撃と占領" });
    for (const button of buttons) {
      expect(table.contains(button) || others.contains(button)).toBe(true);
    }
    fireEvent.click(executeButton());
    expect(advisor().pinned).toBeNull();
    expect(advisor().compareList).toEqual([]);
    await act(settle);
  });

  it("ほかにできる攻撃と占領も、その行から実行できる", async () => {
    const list = screen.getByRole("list", { name: "ほかにできる攻撃と占領" });
    const [button] = within(list).getAllByRole("button", { name: /を実行する$/ });
    const { kills, captures } = smallMap.analysis;
    const target = [...kills, ...captures].find(
      ({ label }) => button.getAttribute("aria-label") === `${label}を実行する`,
    );
    fireEvent.click(button);
    await act(settle);
    expect(executed()).toEqual([{ move: target?.move, board_version: FIRST_VERSION }]);
  });

  it("打った後は、新しい答えがそろうまで前の候補を残し、その手は打たせない", async () => {
    const stop = startAdvisorSync();
    await act(settle);
    // 候補だけが遅れて届く。盤面の版は、先に届いた盤面分析から分かっている
    let answer: () => void = () => {};
    const { candidates } = smallMap;
    engine.advisorAnalyze.mockResolvedValue({ board_version: 8, analysis: smallMap.analysis });
    engine.advisorCandidates.mockImplementation(
      () =>
        new Promise((resolve) => {
          answer = () => resolve({ board_version: 8, candidates });
        }),
    );
    const table = screen.getByRole("table", { name: "候補" });
    fireEvent.click(executeButton());
    await act(settle);
    expect(executed()).toHaveLength(1);
    expect(advisor().boardVersion).toBe(8);
    expect(screen.getByRole("table", { name: "候補" })).toBe(table);
    expect(executeButton(second)).toBeDisabled();

    answer();
    await act(settle);
    expect(executeButton(second)).toBeEnabled();
    stop();
  });

  it("ダブルクリックの 2 回目では、次に並んだ手を打たない", async () => {
    fireEvent.click(executeButton(), { detail: 1 });
    await act(settle);
    expect(executeButton()).toBeEnabled();
    fireEvent.click(executeButton(), { detail: 2 });
    await act(settle);
    expect(executed()).toHaveLength(1);
  });

  it("比べた手も、表から実行できる", async () => {
    for (const { label } of [first, second]) {
      fireEvent.click(screen.getByRole("checkbox", { name: `${label}を比べる` }));
    }
    await act(settle);
    const table = within(screen.getByRole("table", { name: "手の比較" }));
    fireEvent.click(table.getByRole("button", { name: `${second.label}を実行する` }));
    await act(settle);
    expect(executed()).toEqual([{ move: second.move, board_version: FIRST_VERSION }]);
  });

  it("部隊を操作している途中は、実行も任せるのもできない", () => {
    act(() => useGameStore.setState({ interactionState: "unit_selected" }));
    expect(executeButton()).toBeDisabled();
    expect(delegateButton()).toBeDisabled();
  });

  it("おすすめが手番の終了なら、実行のボタンを出さない", () => {
    act(() =>
      useAdvisorStore.setState({
        candidates: {
          ...advisor().candidates,
          value: [{ ...first, label: "ターン終了", move: { kind: "end_turn" } }],
        },
      }),
    );
    const table = within(screen.getByRole("table", { name: "候補" }));
    expect(table.queryByRole("button", { name: /を実行する$/ })).toBeNull();
    expect(delegateButton()).toBeNull();
  });

  it("任せたときに間を置くかを、スイッチで切り替える", () => {
    const pace = screen.getByRole("switch", { name: "間を置く" });
    expect(pace).toBeChecked();
    fireEvent.click(pace);
    expect(useExecutionStore.getState().isPaced).toBe(false);
    expect(pace).not.toBeChecked();
  });

  it("実行を断られたら、理由を出す", async () => {
    engine.advisorExecute.mockResolvedValueOnce({
      error: { code: "stale_board", message: "盤面が変わりました。もう一度聞いてください" },
    });
    fireEvent.click(executeButton());
    await act(settle);
    expect(screen.getByRole("alert")).toHaveTextContent("盤面が変わりました");
  });

  it("任せて打った手を、理由と撃破した部隊を添えて並べる", () => {
    const move: DelegatedMove = {
      label: first.label,
      reason: "標的を減らします",
      unitType: "infantry",
      destroyed: { enemies: ["軽歩兵 (5,7)"], own: [] },
    };
    act(() => useExecutionStore.setState({ running: "delegation", log: [move] }));
    const [item] = within(screen.getByRole("list", { name: "任せた手" })).getAllByRole("listitem");
    expect(item).toHaveTextContent(first.label);
    expect(item).toHaveTextContent("標的を減らします");
    expect(item).toHaveTextContent("撃破: 軽歩兵 (5,7)");
    expect(screen.getByRole("status")).toHaveTextContent("次の手を考えています…");
    // 打っている間は、次の手の候補を出さない
    expect(screen.queryByRole("table", { name: "候補" })).toBeNull();

    act(() => useExecutionStore.setState({ running: null, outcome: "done" }));
    expect(screen.getByRole("status")).toHaveTextContent("End Turn");
    expect(screen.getByRole("list", { name: "任せた手" })).toBeInTheDocument();
  });
});
