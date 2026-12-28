import { Button, Group, Loader, Stack, Text } from "@mantine/core";
import type { ReactNode } from "react";
import { type GameState, isInputLocked, useGameStore } from "../../../store/gameStore";
import { canAsk, canQueryEngine, type Loadable, useAdvisorStore } from "../store/advisorStore";

/** 助言を求められない理由 */
const waitingReason = (game: GameState): string => {
  if (game.gameOver) return "対局が終わりました。";
  if (!canQueryEngine(game)) return "自分の手番になると表示します。";
  if (isInputLocked(game)) return "手を打ち終えると表示します。";
  return "部隊の操作が終わると表示します。";
};

interface AnswerViewProps<T> {
  answer: Loadable<T>;
  children: (value: T) => ReactNode;
}

/** エンジンの答えを表示します。待っている間と、断られたときの表示も引き受けます。 */
export const AnswerView = <T,>({ answer, children }: AnswerViewProps<T>) => {
  const refresh = useAdvisorStore((state) => state.refresh);
  const reason = useGameStore((game) => (canAsk(game) ? null : waitingReason(game)));

  if (answer.value !== null) return children(answer.value);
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
