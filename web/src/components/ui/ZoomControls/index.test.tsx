import { MantineProvider } from "@mantine/core";
import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { ZOOM_BUTTON_FACTOR } from "../../../constants/rendering";
import { useCameraStore } from "../../../store/cameraStore";
import { fitAll, mapPixelSize } from "../../../utils/camera";
import { ZoomControls } from ".";

const VIEWPORT = { width: 1200, height: 800 };

describe("ZoomControls", () => {
  beforeEach(() => {
    useCameraStore.setState(useCameraStore.getInitialState(), true);
    useCameraStore.getState().setViewport(VIEWPORT);
    useCameraStore.getState().setMap(100, 80, "hex");
    render(
      <MantineProvider>
        <ZoomControls />
      </MantineProvider>,
    );
  });

  const press = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
  const scale = () => useCameraStore.getState().camera.scale;

  it("拡大と縮小で、倍率が 1 段ずつ変わる", () => {
    press("拡大");
    expect(scale()).toBeCloseTo(ZOOM_BUTTON_FACTOR);
    press("縮小");
    expect(scale()).toBeCloseTo(1);
    press("縮小");
    expect(scale()).toBeCloseTo(1 / ZOOM_BUTTON_FACTOR);
  });

  it("全体を表示すると、マップ全体が画面に収まる", () => {
    press("全体を表示");
    expect(useCameraStore.getState().camera).toEqual(
      fitAll(mapPixelSize(100, 80, "hex"), VIEWPORT),
    );
  });
});
