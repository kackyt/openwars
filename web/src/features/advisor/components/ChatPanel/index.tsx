import { ActionIcon, Button, CloseButton, Group, Text, Textarea } from "@mantine/core";
import { type KeyboardEvent, type PointerEvent, useEffect, useRef, useState } from "react";
import { useGameStore } from "../../../../store/gameStore";
import { defaultChoices, summaryChoice } from "../../llm/choices";
import { questionContext } from "../../llm/context";
import { canAsk, useAdvisorStore } from "../../store/advisorStore";
import { useChatStore } from "../../store/chatStore";
import { useExecutionStore } from "../../store/executionStore";
import { isConfigured, useLlmSettings } from "../../store/llmSettingsStore";
import { LlmSettingsModal } from "../LlmSettingsModal";
import { content, handle, log, panel } from "./index.css";
import { Reply } from "./Reply";

/** 矢印キー 1 回で変わる高さ (px) */
const HEIGHT_STEP = 24;
/** 最新の返答の始まりからこの幅 (px) までにいれば、追っているとみなす */
const FOLLOW_MARGIN = 40;

/** 上の欄との境目。ドラッグか上下の矢印キーで、会話の高さを変えます。 */
const HeightHandle = () => {
  const height = useAdvisorStore((state) => state.chatHeight);
  const setHeight = useAdvisorStore((state) => state.setChatHeight);
  const drag = useRef<{ y: number; height: number } | null>(null);

  const handlePointerDown = (event: PointerEvent<HTMLDivElement>) => {
    event.currentTarget.setPointerCapture(event.pointerId);
    drag.current = { y: event.clientY, height };
  };
  const handlePointerMove = (event: PointerEvent<HTMLDivElement>) => {
    if (drag.current) setHeight(drag.current.height + drag.current.y - event.clientY);
  };
  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
    event.preventDefault();
    setHeight(height + (event.key === "ArrowUp" ? HEIGHT_STEP : -HEIGHT_STEP));
  };

  return (
    // biome-ignore lint/a11y/useSemanticElements: 動かせる区切りは hr では表せない
    <div
      role="separator"
      aria-label="会話の高さ"
      aria-orientation="horizontal"
      aria-valuenow={Math.round(height)}
      tabIndex={0}
      title="ドラッグで高さを変える"
      className={handle}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={() => {
        drag.current = null;
      }}
      onKeyDown={handleKeyDown}
    />
  );
};

/** 質問に添える対象。選んでいる対象は外せます。 */
const QuestionTarget = () => {
  const pinned = useAdvisorStore((state) => state.pinned);
  const pin = useAdvisorStore((state) => state.pin);
  // 説明はストアから作るので、もとになる値が変わったら作り直す
  useAdvisorStore((state) => state.tab);
  useAdvisorStore((state) => state.candidates);
  const { label } = questionContext();
  return (
    <Group role="group" aria-label="質問の対象" gap={6} wrap="nowrap">
      <Text size="xs" c="dimmed" truncate>
        対象: {label}
      </Text>
      {pinned && <CloseButton size="xs" aria-label="対象を外す" onClick={() => pin(null)} />}
    </Group>
  );
};

const QuestionForm = () => {
  const draft = useChatStore((state) => state.draft);
  const setDraft = useChatStore((state) => state.setDraft);
  const send = useChatStore((state) => state.send);
  const choose = useChatStore((state) => state.choose);
  const stop = useChatStore((state) => state.stop);
  const offered = useChatStore((state) => state.offered);
  const streaming = useChatStore((state) =>
    state.turns.some(({ status }) => status === "streaming"),
  );
  const tab = useAdvisorStore((state) => state.tab);
  const pinned = useAdvisorStore((state) => state.pinned);
  const log = useExecutionStore((state) => state.log);
  const outcome = useExecutionStore((state) => state.outcome);
  const askable = useGameStore(canAsk);
  const canSend = askable && !streaming;
  // 任せている途中は、まだまとめられない
  const summary = outcome && summaryChoice(log, outcome);
  const choices = [
    ...(summary ? [summary] : []),
    ...(offered.length > 0 ? offered : defaultChoices(tab, pinned)),
  ];

  const submit = () => {
    if (!canSend || !draft.trim()) return;
    setDraft("");
    void send(draft);
  };

  return (
    <>
      <QuestionTarget />
      <Group gap={6} role="group" aria-label="選択肢">
        {choices.map((choice) => (
          <Button
            key={choice.label}
            size="compact-xs"
            variant="default"
            disabled={choice.kind !== "show" && !canSend}
            onClick={() => void choose(choice)}
          >
            {choice.label}
          </Button>
        ))}
      </Group>
      <Group gap={6} align="flex-end" wrap="nowrap">
        <Textarea
          aria-label="質問"
          placeholder="参謀に相談する…"
          flex={1}
          autosize
          minRows={1}
          maxRows={4}
          value={draft}
          onChange={(event) => setDraft(event.currentTarget.value)}
          onKeyDown={(event) => {
            // 日本語の変換を決める Enter では送らない
            // Safari は、その Enter を変換中とは伝えず、文字の決まらないキー（229）として伝える
            const composing = event.nativeEvent.isComposing || event.keyCode === 229;
            if (event.key !== "Enter" || event.shiftKey || composing) return;
            event.preventDefault();
            submit();
          }}
        />
        {streaming ? (
          <Button size="sm" color="red" variant="light" onClick={stop}>
            止める
          </Button>
        ) : (
          <Button size="sm" disabled={!canSend || !draft.trim()} onClick={submit}>
            送信
          </Button>
        )}
      </Group>
    </>
  );
};

/** 質問と返答の一覧。最新の返答を見ている間は、届いた分を追って動きます。 */
const ChatLog = () => {
  const turns = useChatStore((state) => state.turns);
  const ref = useRef<HTMLDivElement>(null);
  const following = useRef(true);

  // biome-ignore lint/correctness/useExhaustiveDependencies: 返答が届くたびに、下端へ動かす
  useEffect(() => {
    const element = ref.current;
    const last = element?.lastElementChild;
    if (!element || !(last instanceof HTMLElement) || !following.current) return;
    // 長い返答では、下端でなく質問から読めるようにする
    const bottom = element.scrollHeight - element.clientHeight;
    element.scrollTop = Math.min(bottom, last.offsetTop - element.offsetTop);
  }, [turns]);

  return (
    <div
      ref={ref}
      role="log"
      aria-label="会話"
      className={log}
      onScroll={({ currentTarget: element }) => {
        const last = element.lastElementChild;
        const start = last instanceof HTMLElement ? last.offsetTop - element.offsetTop : 0;
        const bottom = element.scrollHeight - element.clientHeight;
        // 前の会話を読み返している間は、返答が届いても動かさない
        following.current = element.scrollTop >= Math.min(bottom, start) - FOLLOW_MARGIN;
      }}
    >
      {turns.length === 0 && (
        <Text size="xs" c="dimmed" py={6}>
          見ている内容について質問できます。一覧の行を押すと、その対象について聞けます。
        </Text>
      )}
      {turns.map((turn) => (
        <Reply key={turn.id} turn={turn} />
      ))}
    </div>
  );
};

/**
 * 会話の欄コンポーネント
 * どの欄を見ていても使えます。LLM を呼ぶのは、質問を送るか選択肢を押したときだけです。
 */
export const ChatPanel = () => {
  const [settingsOpened, setSettingsOpened] = useState(false);
  const folded = useAdvisorStore((state) => state.chatFolded);
  const setFolded = useAdvisorStore((state) => state.setChatFolded);
  const height = useAdvisorStore((state) => state.chatHeight);
  const totalTokens = useChatStore((state) => state.totalTokens);
  const configured = useLlmSettings(isConfigured);
  const openSettings = () => setSettingsOpened(true);

  return (
    <section
      aria-label="LLM との会話"
      className={panel}
      // 下に出すサイドバーは低いので、上の欄が隠れないように割合でも抑える
      // 未設定なら案内だけなので、中身の高さにして上の欄を広く使う
      style={folded || !configured ? undefined : { height: `min(${height}px, 70%)` }}
    >
      {!folded && configured && <HeightHandle />}
      <Group justify="space-between" px={14} py={4} wrap="nowrap">
        <Text size="xs" c="dimmed">
          会話
        </Text>
        <Group gap={6} wrap="nowrap">
          {totalTokens > 0 && (
            <Text size="xs" c="dimmed" title="この対局で使ったトークンの累計">
              {totalTokens.toLocaleString("ja-JP")} トークン
            </Text>
          )}
          <Button size="compact-xs" variant="subtle" color="gray" onClick={openSettings}>
            設定
          </Button>
          <ActionIcon
            size="sm"
            variant="subtle"
            color="gray"
            aria-label={folded ? "会話を広げる" : "会話をたたむ"}
            onClick={() => setFolded(!folded)}
          >
            {folded ? "▴" : "▾"}
          </ActionIcon>
        </Group>
      </Group>
      {!folded && (
        <div className={content}>
          {configured ? (
            <>
              <ChatLog />
              <QuestionForm />
            </>
          ) : (
            <>
              <Text size="sm">
                LLM を設定すると、手や戦略の理由を質問できます。ほかの欄は、設定しなくても使えます。
              </Text>
              <Button size="sm" variant="default" onClick={openSettings}>
                LLM を設定する
              </Button>
            </>
          )}
        </div>
      )}
      <LlmSettingsModal opened={settingsOpened} onClose={() => setSettingsOpened(false)} />
    </section>
  );
};
