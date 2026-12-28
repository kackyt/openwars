import { Button, Group, Loader, Paper, Stack, Switch, Text } from "@mantine/core";
import { useEffect, useRef } from "react";
import { useGameStore } from "../../../../store/gameStore";
import { useBoardView } from "../../hooks";
import { canAsk, keptAnswers, useAdvisorStore } from "../../store/advisorStore";
import {
  type DelegatedMove,
  type DelegationOutcome,
  useExecutionStore,
} from "../../store/executionStore";
import type { ProposedMove } from "../../types";
import { UnitIcon } from "../icons";
import { mark } from "../parts.css";
import { Section } from "../Section";
import * as css from "./index.css";

/** 盤面を動かすボタンの見た目 */
const buttonLook = { size: "compact-xs", variant: "light" } as const;

interface ExecuteButtonProps {
  move: ProposedMove;
  /** 手を見たときの盤面。変わっていたら押せない */
  revision: number;
  /** 並んだ手を区別する名前 */
  label: string;
}

/**
 * 手を 1 つ実行するボタンコンポーネント
 * どの手を打つのかが分かるように、手の表記のすぐ下に置きます。手番を終える手には出しません。
 */
export const ExecuteButton = ({ move, revision, label }: ExecuteButtonProps) => {
  const askable = useGameStore(canAsk);
  const isCurrent = useAdvisorStore((state) => state.revision === revision);
  // 新しい答えを待つ間は前の盤面の手が並んでいるので、押せなくする
  const isAnswered = useAdvisorStore((state) => state.boardVersion !== null && !keptAnswers(state));
  const execute = useExecutionStore((state) => state.execute);
  if (move.kind === "end_turn") return null;
  return (
    <Button
      {...buttonLook}
      aria-label={`${label}を実行する`}
      title={isCurrent ? undefined : "盤面が変わったので実行できません"}
      disabled={!askable || !isCurrent || !isAnswered}
      onClick={({ detail }) => {
        // 打つと次の手が同じ場所に並ぶ。ダブルクリックの 2 回目で、その手まで打たない
        if (detail <= 1) void execute(move, revision);
      }}
    >
      実行する
    </Button>
  );
};

/** 手番の残りを任せるボタンコンポーネント。 */
const DelegateButton = () => {
  const askable = useGameStore(canAsk);
  const delegate = useExecutionStore((state) => state.delegate);
  return (
    <Button
      {...buttonLook}
      title="おすすめの手を、手番終了の直前まで続けて打ちます"
      disabled={!askable}
      onClick={() => void delegate()}
    >
      この手番は任せる
    </Button>
  );
};

/** 任せたときに、1 手ごとに間を置くかのスイッチコンポーネント。 */
const PaceSwitch = () => {
  const isPaced = useExecutionStore((state) => state.isPaced);
  const setPaced = useExecutionStore((state) => state.setPaced);
  return (
    <Switch
      size="xs"
      label="間を置く"
      title="1 手ごとに少し待ち、動きを追えるようにします"
      checked={isPaced}
      onChange={({ currentTarget }) => setPaced(currentTarget.checked)}
    />
  );
};

/** 手番の残りを任せる操作コンポーネント。 */
export const DelegateControls = () => (
  <Group gap="sm" wrap="nowrap">
    <PaceSwitch />
    <DelegateButton />
  </Group>
);

/**
 * 任せている間に、盤面の上に出すコンポーネント
 * サイドバーを閉じていても止められるように、サイドバーの外に置きます。
 */
export const DelegationControl = () => {
  const running = useExecutionStore((state) => state.running === "delegation");
  const stopping = useExecutionStore((state) => state.stopping);
  const stop = useExecutionStore((state) => state.stop);
  if (!running) return null;
  return (
    <Paper role="group" aria-label="参謀に任せています" shadow="md" p="xs" radius="md" withBorder>
      <Group gap="sm" wrap="nowrap">
        <Loader size="xs" />
        <Text size="sm">参謀に任せています</Text>
        <Button size="xs" color="red" disabled={stopping} onClick={stop}>
          {stopping ? "止めています…" : "止める"}
        </Button>
      </Group>
    </Paper>
  );
};

const OUTCOME_TEXT: Record<DelegationOutcome, string | null> = {
  done: "打ち終えました。手番を終えるには End Turn を押してください。",
  stopped: "止めました。",
  limit: "手数の上限に達したので止めました。",
  // 理由は ExecutionError が出す
  failed: null,
};

const DelegatedMoveRow = ({ move, index }: { move: DelegatedMove; index: number }) => {
  const { faction } = useBoardView();
  const { enemies, own } = move.destroyed;
  return (
    <li className={css.entry}>
      <span className={mark.plain}>{index + 1}</span>
      <span>{move.unitType && <UnitIcon type={move.unitType} faction={faction} />}</span>
      <div>
        <div className={css.label}>{move.label}</div>
        <Text size="xs" c="dimmed">
          {move.reason}
        </Text>
        {enemies.length > 0 && (
          <Text size="xs" c="green.4">
            撃破: {enemies.join("、")}
          </Text>
        )}
        {own.length > 0 && (
          <Text size="xs" c="red.4">
            損失: {own.join("、")}
          </Text>
        )}
      </div>
    </li>
  );
};

/** 任せて打った手と、その理由の一覧コンポーネント。打つたびに末尾へ加え、見える位置へ動かします。 */
export const DelegationLog = () => {
  const running = useExecutionStore((state) => state.running === "delegation");
  const log = useExecutionStore((state) => state.log);
  const outcome = useExecutionStore((state) => state.outcome);
  const end = useRef<HTMLDivElement>(null);

  // biome-ignore lint/correctness/useExhaustiveDependencies: 手が増えるたびに動かす
  useEffect(() => {
    if (running) end.current?.scrollIntoView?.({ block: "nearest" });
  }, [running, log]);

  if (!running && log.length === 0) return null;
  const result = !running && outcome && OUTCOME_TEXT[outcome];
  return (
    <Section title="任せた手">
      <Stack gap="xs">
        {result && (
          <Text size="sm" role="status">
            {result}
          </Text>
        )}
        {log.length > 0 && (
          <ol className={css.log} aria-label="任せた手">
            {log.map((move, i) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: 後ろへ伸びるだけで、並びは変わらない
              <DelegatedMoveRow key={i} move={move} index={i} />
            ))}
          </ol>
        )}
        <div ref={end}>
          {running && (
            <Text size="sm" role="status">
              <Loader size={12} mr={6} />
              次の手を考えています…
            </Text>
          )}
        </div>
      </Stack>
    </Section>
  );
};

/** 手を実行できなかった理由のコンポーネント。 */
export const ExecutionError = () => {
  const message = useExecutionStore((state) => state.message);
  return message ? (
    <Text size="sm" c="red" role="alert">
      {message}
    </Text>
  ) : null;
};
