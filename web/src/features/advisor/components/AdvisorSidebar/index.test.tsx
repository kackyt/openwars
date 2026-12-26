import { MantineProvider } from "@mantine/core";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { reservedSpace } from "../../layout";
import { useAdvisorStore } from "../../store/advisorStore";
import { smallMap } from "../../testing/fixtures";
import { type FakeEngine, resetAdvisor, settle, showScene } from "../../testing/game";
import { AdvisorSidebar, AdvisorToggle } from ".";

describe("AdvisorSidebar", () => {
  let engine: FakeEngine;
  const isOpen = () => useAdvisorStore.getState().open;
  const pressA = (target: Element | Window = window, init: KeyboardEventInit = {}) =>
    fireEvent.keyDown(target, { key: "a", ...init });

  beforeEach(async () => {
    resetAdvisor();
    engine = showScene(smallMap);
    render(
      <MantineProvider>
        <input aria-label="ほかの入力欄" />
        <AdvisorToggle />
        <AdvisorSidebar />
      </MantineProvider>,
    );
    await act(settle);
  });

  it("最初は閉じていて、ボタンで開き、× で閉じる", async () => {
    expect(screen.queryByRole("complementary", { name: "助言" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "助言を開く" }));
    await act(settle);
    expect(screen.getByRole("complementary", { name: "助言" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "助言を開く" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "助言を閉じる" }));
    expect(screen.queryByRole("complementary", { name: "助言" })).toBeNull();
  });

  it("3 つの欄を切り替えられる", async () => {
    act(() => useAdvisorStore.getState().setOpen(true));
    await act(settle);
    for (const [name, tab] of [
      ["戦略", "strategy"],
      ["脅威", "threat"],
      ["おすすめ", "recommend"],
    ]) {
      fireEvent.click(screen.getByRole("tab", { name }));
      expect(useAdvisorStore.getState().tab).toBe(tab);
      expect(screen.getByRole("tab", { name })).toHaveAttribute("aria-selected", "true");
    }
    await act(settle);
  });

  it("A キーで開閉する", async () => {
    pressA();
    expect(isOpen()).toBe(true);
    pressA(window, { key: "A" });
    expect(isOpen()).toBe(false);
    await act(settle);
  });

  it("文字の入力中、修飾キー付き、変換中、押しっぱなしの A では開閉しない", () => {
    pressA(screen.getByLabelText("ほかの入力欄"));
    pressA(window, { ctrlKey: true });
    pressA(window, { metaKey: true });
    pressA(window, { altKey: true });
    pressA(window, { isComposing: true });
    pressA(window, { repeat: true });
    expect(isOpen()).toBe(false);
  });

  it("求めている間は考え中と出し、断られたら理由と「もう一度」を出す", async () => {
    let answer: (value: unknown) => void = () => {};
    engine.advisorCandidates.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    );
    pressA();
    await act(settle);
    expect(screen.getByText("考え中…")).toBeInTheDocument();

    answer({ error: { code: "no_proposal", message: "提案できる手が見つかりません" } });
    await act(settle);
    expect(screen.getByText("提案できる手が見つかりません")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "もう一度" }));
    await act(settle);
    expect(screen.queryByText("提案できる手が見つかりません")).toBeNull();
  });
});

describe("盤面の表示領域", () => {
  const space = (open: boolean, width: number, height = 800) =>
    reservedSpace(open, { width, height });

  it("広い窓では、開いた分だけ盤面の幅を狭める", () => {
    expect(space(true, 1200)).toEqual({ right: 390, bottom: 0 });
    expect(space(true, 900)).toEqual({ right: 390, bottom: 0 });
  });

  it("中くらいの窓では、盤面に重ねる", () => {
    expect(space(true, 899)).toEqual({ right: 0, bottom: 0 });
    expect(space(true, 600)).toEqual({ right: 0, bottom: 0 });
  });

  it("スマートフォンの幅では、下に出して盤面を上に残す", () => {
    expect(space(true, 375, 667)).toEqual({ right: 0, bottom: 367 });
  });

  it("閉じていれば、盤面をすべて使う", () => {
    expect(space(false, 1200)).toEqual({ right: 0, bottom: 0 });
    expect(space(false, 375)).toEqual({ right: 0, bottom: 0 });
  });
});
