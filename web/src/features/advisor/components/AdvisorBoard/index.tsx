import { useCallback, useEffect } from "react";
import { GameCanvas } from "../../../../components/game/GameCanvas";
import { useCameraStore } from "../../../../store/cameraStore";
import { useGameStore } from "../../../../store/gameStore";
import type { ReservedSpace } from "../../layout";
import { AdvisorOverlay, AdvisorUnderlay } from "../../overlay/AdvisorLayer";
import { overlayCells } from "../../overlay/model";
import { useOverlay, useReplyOverlay } from "../../overlay/useOverlay";
import { isTabAnswered, useAdvisorStore } from "../../store/advisorStore";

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
  const answered = useAdvisorStore(isTabAnswered);
  const operating = useGameStore((state) => state.interactionState !== "idle");
  const clearCameraRequest = useAdvisorStore((state) => state.clearCameraRequest);
  const focusCells = useCameraStore((state) => state.focusCells);
  const revealCells = useCameraStore((state) => state.revealCells);

  // 欄を切り替えたか、開いたか、返答が終わった後に、見る範囲を合わせる
  useEffect(() => {
    // 移動先や標的を選んでいる間に盤面を動かすと、違うマスを押させてしまう。操作が終わるまで待つ
    if (!cameraRequest || operating) return;
    const isReply = cameraRequest === "reply";
    // 戦略の欄は 2 つの答えを重ねる。先に届いた方だけに合わせると、危ない部隊が見る範囲から漏れる
    if (!isReply && !answered) return;
    const cells = overlayCells(isReply ? reply : overlay);
    if (cells.length === 0) {
      // 見せるものがなければ、予約を残さない。残すと、何手番も後に突然動く
      clearCameraRequest();
      return;
    }
    if (cameraRequest === "focus") focusCells(cells);
    else revealCells(cells);
    clearCameraRequest();
  }, [
    operating,
    answered,
    cameraRequest,
    overlay,
    reply,
    focusCells,
    revealCells,
    clearCameraRequest,
  ]);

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
