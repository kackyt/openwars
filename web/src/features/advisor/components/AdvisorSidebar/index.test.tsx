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
    expect(screen.queryByRole("complementary", { name: "参謀本部" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "参謀本部を開く" }));
    await act(settle);
    expect(screen.getByRole("complementary", { name: "参謀本部" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "参謀本部を開く" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "参謀本部を閉じる" }));
    expect(screen.queryByRole("complementary", { name: "参謀本部" })).toBeNull();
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

  it("設定などの画面を開いている間と、文字のないキーでは、開閉しない", () => {
    fireEvent.keyDown(window, { key: undefined });
    const dialog = document.createElement("div");
    dialog.setAttribute("aria-modal", "true");
    document.body.append(dialog);
    pressA();
    expect(isOpen()).toBe(false);
    dialog.remove();
  });

  it("回答を待つ間は「参謀が考えています…」と出し、断られたら理由と「もう一度」を出す", async () => {
    let answer: (value: unknown) => void = () => {};
    engine.advisorCandidates.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    );
    pressA();
    await act(settle);
    expect(screen.getByText("参謀が考えています…")).toBeInTheDocument();

    answer({ error: { code: "no_proposal", message: "提案できる手が見つかりません" } });
    await act(settle);
    expect(screen.getByText("提案できる手が見つかりません")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "もう一度" }));
    await act(settle);
    expect(screen.queryByText("提案できる手が見つかりません")).toBeNull();
  });
});

describe("盤面の表示領域", () => {
  const space = (open: boolean, width: number, height: number) =>
    reservedSpace(open, { width, height });

  it("横に広い窓では、右に出した分だけ盤面の幅を狭める", () => {
    expect(space(true, 1200, 800)).toEqual({ right: 390, bottom: 0 });
    expect(space(true, 900, 1200)).toEqual({ right: 390, bottom: 0 });
    // 横向きのスマートフォン
    expect(space(true, 844, 390)).toEqual({ right: 390, bottom: 0 });
  });

  it("縦長の狭い窓では、下に出した分だけ盤面の高さを低くする", () => {
    expect(space(true, 375, 667)).toEqual({ right: 0, bottom: 367 });
    expect(space(true, 768, 1024)).toEqual({ right: 0, bottom: 563 });
    expect(space(true, 500, 400)).toEqual({ right: 0, bottom: 220 });
  });

  it("どの大きさの窓でも、盤面がサイドバーの下に隠れない", () => {
    for (let width = 320; width <= 1920; width += 40) {
      for (let height = 320; height <= 1200; height += 40) {
        const { right, bottom } = space(true, width, height);
        expect(right + bottom).toBeGreaterThan(0);
        expect(width - right).toBeGreaterThan(200);
      }
    }
  });

  it("閉じていれば、盤面をすべて使う", () => {
    expect(space(false, 1200, 800)).toEqual({ right: 0, bottom: 0 });
    expect(space(false, 375, 667)).toEqual({ right: 0, bottom: 0 });
  });
});
