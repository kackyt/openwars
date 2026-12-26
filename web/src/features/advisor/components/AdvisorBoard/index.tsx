import { useCallback, useEffect } from "react";
import { GameCanvas } from "../../../../components/game/GameCanvas";
import { useCameraStore } from "../../../../store/cameraStore";
import type { ReservedSpace } from "../../layout";
import { AdvisorOverlay, AdvisorUnderlay } from "../../overlay/AdvisorLayer";
import { overlayCells } from "../../overlay/model";
import { useOverlay, useReplyOverlay } from "../../overlay/useOverlay";
import { useAdvisorStore } from "../../store/advisorStore";

/** 助言に関係のない部隊の濃さ */
const UNRELATED_ALPHA = 0.5;

interface AdvisorBoardProps {
  reserved: ReservedSpace;
}

/**
 * 助言の印を重ねた盤面コンポーネント
 * サイドバーを閉じている間は、印を何も重ねません。
 */
export const AdvisorBoard = ({ reserved }: AdvisorBoardProps) => {
  const overlay = useOverlay();
  const reply = useReplyOverlay();
  const cameraRequest = useAdvisorStore((state) => state.cameraRequest);
  const clearCameraRequest = useAdvisorStore((state) => state.clearCameraRequest);
  const focusCells = useCameraStore((state) => state.focusCells);
  const revealCells = useCameraStore((state) => state.revealCells);

  // 欄を切り替えたか開いた後、最初に印が出たときに、見る範囲を合わせる
  useEffect(() => {
    if (!cameraRequest) return;
    const cells = overlayCells(cameraRequest === "reply" ? reply : overlay);
    if (cells.length === 0) return;
    if (cameraRequest === "focus") focusCells(cells);
    else revealCells(cells);
    clearCameraRequest();
  }, [cameraRequest, overlay, reply, focusCells, revealCells, clearCameraRequest]);

  const { litUnits } = overlay;
  const unitAlpha = useCallback(
    (id: string) => (litUnits && !litUnits.includes(id) ? UNRELATED_ALPHA : 1),
    [litUnits],
  );

  return (
    <GameCanvas
      reservedRight={reserved.right}
      reservedBottom={reserved.bottom}
      underUnits={<AdvisorUnderlay overlay={overlay} />}
      overUnits={<AdvisorOverlay overlay={overlay} />}
      unitAlpha={unitAlpha}
    />
  );
};
