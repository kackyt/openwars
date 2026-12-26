import { Button, Stack } from "@mantine/core";
import { ZOOM_BUTTON_FACTOR } from "../../../constants/rendering";
import { useCameraStore } from "../../../store/cameraStore";
import { zoomControlsContainer } from "./index.css";

/**
 * 拡大縮小ボタンコンポーネント
 * マップの倍率を、画面の中央を基準に変えます。
 */
export const ZoomControls = () => {
  const zoomCenter = useCameraStore((state) => state.zoomCenter);
  const fitAll = useCameraStore((state) => state.fitAll);

  const buttons = [
    { name: "拡大", face: "＋", onClick: () => zoomCenter(ZOOM_BUTTON_FACTOR) },
    { name: "縮小", face: "−", onClick: () => zoomCenter(1 / ZOOM_BUTTON_FACTOR) },
    { name: "全体を表示", face: "全体", onClick: fitAll },
  ];

  return (
    <Stack gap={4} className={zoomControlsContainer}>
      {buttons.map(({ name, face, onClick }) => (
        <Button
          key={name}
          aria-label={name}
          title={name}
          variant="default"
          size="sm"
          px="xs"
          onClick={onClick}
        >
          {face}
        </Button>
      ))}
    </Stack>
  );
};
