import { act, fireEvent, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { useGameStore } from "../../../../store/gameStore";
import { useAdvisorStore } from "../../store/advisorStore";
import { useExecutionStore } from "../../store/executionStore";
import { smallMap } from "../../testing/fixtures";
import { type FakeEngine, resetAdvisor, showScene } from "../../testing/game";
import { show } from "../../testing/render";
import { AdvisorSidebar } from "../AdvisorSidebar";
import { DelegationControl } from ".";

describe("DelegationControl", () => {
  let engine: FakeEngine;

  beforeEach(async () => {
    resetAdvisor();
    engine = showScene(smallMap);
    act(() => useAdvisorStore.getState().setOpen(true));
    await show(
      <>
        <AdvisorSidebar />
        <DelegationControl />
      </>,
    );
  });

  it("任せた後にサイドバーを閉じても、盤面のボタンで止められる", async () => {
    expect(screen.queryByRole("button", { name: "止める" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "この手番は任せる" }));
    fireEvent.click(screen.getByRole("button", { name: "参謀本部を閉じる" }));
    expect(screen.queryByRole("complementary", { name: "参謀本部" })).toBeNull();

    await act(() =>
      expect.poll(() => engine.advisorExecute.mock.calls.length).toBeGreaterThanOrEqual(1),
    );
    fireEvent.click(screen.getByRole("button", { name: "止める" }));
    expect(screen.getByRole("button", { name: "止めています…" })).toBeDisabled();
    const count = engine.advisorExecute.mock.calls.length;

    await act(() => expect.poll(() => useExecutionStore.getState().running).toBeNull());
    expect(engine.advisorExecute.mock.calls.length).toBe(count);
    expect(screen.queryByRole("group", { name: "参謀に任せています" })).toBeNull();
    expect(useGameStore.getState().interactionState).toBe("idle");
  });
});
