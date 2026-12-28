import { Button, Group, Loader, Stack, Text } from "@mantine/core";
import type { MouseEvent, ReactNode } from "react";
import { type GameState, isInputLocked, useGameStore } from "../../../store/gameStore";
import { canAsk, canQueryEngine, type Loadable, useAdvisorStore } from "../store/advisorStore";
import { content } from "./AnswerView.css";

/** 助言を求められない理由 */
const waitingReason = (game: GameState): string => {
  if (game.gameOver) return "対局が終わりました。";
  if (!canQueryEngine(game)) return "自分の手番になると表示します。";
  if (isInputLocked(game)) return "手を打ち終えると表示します。";
  return "部隊の操作が終わると表示します。";
};

/** 前の盤面の助言を、今の盤面で選ばせない */
const ignoreClick = (event: MouseEvent) => {
  event.preventDefault();
  event.stopPropagation();
};

interface AnswerViewProps<T> {
  answer: Loadable<T>;
  /** 新しい答えを待つ間に出している、前の盤面の答えか。薄くして、押せなくする */
  stale: boolean;
  children: (value: T) => ReactNode;
}

/** エンジンの答えを表示します。待っている間と、断られたときの表示も引き受けます。 */
export const AnswerView = <T,>({ answer, stale, children }: AnswerViewProps<T>) => {
  const refresh = useAdvisorStore((state) => state.refresh);
  const reason = useGameStore((game) => (canAsk(game) ? null : waitingReason(game)));

  if (answer.value !== null) {
    // 答えが入れ替わっても同じ部品のままにして、開いた一覧やスクロールの位置を保つ
    return (
      <div
        className={stale ? content.stale : content.current}
        aria-busy={stale}
        onClickCapture={stale ? ignoreClick : undefined}
      >
        {children(answer.value)}
      </div>
    );
  }
  if (answer.status === "error") {
    return (
      <Stack gap="xs" align="flex-start">
        <Text size="sm" role="alert">
          {answer.message}
        </Text>
        <Button size="xs" variant="default" onClick={() => void refresh()}>
          もう一度
        </Button>
      </Stack>
    );
  }
  if (reason) {
    return (
      <Text size="sm" c="dimmed">
        {reason}
      </Text>
    );
  }
  return (
    <Group gap="xs">
      <Loader size="xs" />
      <Text size="sm" c="dimmed">
        参謀が考えています…
      </Text>
    </Group>
  );
};
