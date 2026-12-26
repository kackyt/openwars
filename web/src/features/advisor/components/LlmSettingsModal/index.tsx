import {
  Autocomplete,
  Button,
  Checkbox,
  Group,
  List,
  Modal,
  PasswordInput,
  Stack,
  Text,
  TextInput,
} from "@mantine/core";
import { useEffect, useRef, useState } from "react";
import { listModels, testConnection } from "../../llm/client";
import {
  type LlmSettings,
  normalizeBaseUrl,
  PRESETS,
  sameOrigin,
  useLlmSettings,
} from "../../store/llmSettingsStore";

interface LlmSettingsModalProps {
  opened: boolean;
  onClose: () => void;
}

type Notice = { kind: "ok" | "error"; text: string } | null;

const currentSettings = (): LlmSettings => {
  const { baseUrl, apiKey, model, toolSupport } = useLlmSettings.getState();
  return { baseUrl, apiKey, model, toolSupport };
};

/** 設定の入力欄。開くたびに、保存した設定から始めます。 */
const SettingsForm = ({ onClose }: { onClose: () => void }) => {
  const [draft, setDraft] = useState(currentSettings);
  const [models, setModels] = useState<string[]>([]);
  const [notice, setNotice] = useState<Notice>(null);
  const [busy, setBusy] = useState<"models" | "test" | null>(null);
  const request = useRef<AbortController | null>(null);
  const change = (patch: Partial<LlmSettings>) => setDraft((state) => ({ ...state, ...patch }));

  // 閉じたら、待っている通信をやめる
  useEffect(() => () => request.current?.abort(), []);

  const normalized = normalizeBaseUrl(draft.baseUrl);
  const urlError = draft.baseUrl !== "" && !normalized.ok ? normalized.reason : null;

  const changeBaseUrl = (baseUrl: string) =>
    setDraft((state) => ({
      ...state,
      baseUrl,
      // 前の接続先のキーを、別の接続先へ送らない
      apiKey: sameOrigin(state.baseUrl, baseUrl) ? state.apiKey : "",
    }));

  /** 入力中の設定で接続先に問い合わせ、結果か失敗の理由を出します。 */
  const ask = async (
    kind: "models" | "test",
    run: (settings: LlmSettings, signal: AbortSignal) => Promise<string>,
  ) => {
    if (!normalized.ok) return;
    const controller = new AbortController();
    request.current = controller;
    setBusy(kind);
    setNotice(null);
    try {
      const text = await run({ ...draft, baseUrl: normalized.url }, controller.signal);
      setNotice({ kind: "ok", text });
    } catch (error) {
      if (controller.signal.aborted) return;
      setNotice({ kind: "error", text: error instanceof Error ? error.message : String(error) });
    } finally {
      setBusy(null);
    }
  };

  const fetchModels = () =>
    ask("models", async (settings, signal) => {
      const found = await listModels(settings, signal);
      setModels(found);
      return `${found.length} 個のモデルが見つかりました`;
    });

  const test = () =>
    ask("test", async (settings, signal) => {
      const { toolSupport } = await testConnection(settings, signal);
      change({ toolSupport });
      return toolSupport
        ? "つながりました。このモデルは tool に対応しています。"
        : "つながりました。このモデルは tool には対応していません。説明と質問はできます。";
    });

  return (
    <Stack gap="sm">
      <Group gap="xs">
        {PRESETS.map(({ name, baseUrl }) => (
          <Button key={name} size="xs" variant="default" onClick={() => changeBaseUrl(baseUrl)}>
            {name}
          </Button>
        ))}
      </Group>
      <TextInput
        label="接続先 URL"
        description="OpenAI の Chat Completions 互換の API"
        placeholder="https://api.openai.com/v1"
        value={draft.baseUrl}
        error={urlError}
        onChange={(event) => changeBaseUrl(event.currentTarget.value)}
      />
      <PasswordInput
        label="API キー"
        autoComplete="off"
        value={draft.apiKey}
        onChange={(event) => change({ apiKey: event.currentTarget.value.trim() })}
      />
      <Group align="flex-end" gap="xs" wrap="nowrap">
        <Autocomplete
          label="モデル"
          flex={1}
          limit={50}
          maxDropdownHeight={240}
          data={models}
          value={draft.model}
          onChange={(model) => change({ model })}
        />
        <Button
          variant="default"
          loading={busy === "models"}
          disabled={!normalized.ok || busy !== null}
          onClick={() => void fetchModels()}
        >
          モデルの一覧を取得
        </Button>
      </Group>
      <Checkbox
        label="tool に対応している"
        description="外すと、盤面の情報を質問に添えて送ります。自由文での手の比較はできません。"
        checked={draft.toolSupport}
        onChange={(event) => change({ toolSupport: event.currentTarget.checked })}
      />
      {notice && (
        <Text
          size="sm"
          role={notice.kind === "ok" ? "status" : "alert"}
          c={notice.kind === "ok" ? "green" : "red"}
        >
          {notice.text}
        </Text>
      )}
      <List size="xs" c="dimmed">
        <List.Item>キーはこのブラウザにだけ保存し、指定した接続先にだけ送ります。</List.Item>
        <List.Item>共用の端末では、キーを保存しないでください。</List.Item>
        <List.Item>
          盤面の情報と会話は、接続先へ送られます。料金は接続先から請求されます。
        </List.Item>
      </List>
      <Group justify="space-between">
        <Button
          variant="subtle"
          color="red"
          onClick={() => {
            useLlmSettings.getState().forgetKey();
            change({ apiKey: "" });
          }}
        >
          保存したキーを削除
        </Button>
        <Group gap="xs">
          <Button
            variant="default"
            loading={busy === "test"}
            disabled={!normalized.ok || draft.model.trim() === "" || busy !== null}
            onClick={() => void test()}
          >
            接続テスト
          </Button>
          <Button
            disabled={!normalized.ok}
            onClick={() => {
              useLlmSettings.getState().update({ ...draft, model: draft.model.trim() });
              onClose();
            }}
          >
            保存
          </Button>
        </Group>
      </Group>
    </Stack>
  );
};

/** LLM の接続の設定画面コンポーネント。ボタンを押すまで、どこにも通信しません。 */
export const LlmSettingsModal = ({ opened, onClose }: LlmSettingsModalProps) => (
  <Modal opened={opened} onClose={onClose} title="LLM の設定" size="lg">
    <SettingsForm onClose={onClose} />
  </Modal>
);
