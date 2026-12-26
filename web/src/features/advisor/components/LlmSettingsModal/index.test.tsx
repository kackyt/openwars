import { act, fireEvent, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useLlmSettings } from "../../store/llmSettingsStore";
import { settle } from "../../testing/game";
import { show } from "../../testing/render";
import { LlmSettingsModal } from ".";

const KEY = "sk-secret-123";
const fetchMock = vi.fn<typeof fetch>();
vi.stubGlobal("fetch", fetchMock);

describe("LlmSettingsModal", () => {
  const field = (name: string) =>
    screen.getByLabelText<HTMLInputElement>(name, { selector: "input" });
  const type = (name: string, value: string) =>
    fireEvent.change(field(name), { target: { value } });
  const press = async (name: string) => {
    fireEvent.click(screen.getByRole("button", { name }));
    await act(settle);
  };
  const onClose = vi.fn();

  beforeEach(async () => {
    localStorage.clear();
    useLlmSettings.setState(useLlmSettings.getInitialState(), true);
    useLlmSettings
      .getState()
      .update({ baseUrl: "https://a.example/v1", apiKey: KEY, model: "model-a" });
    onClose.mockReset();
    await show(<LlmSettingsModal opened onClose={onClose} />);
  });
  afterEach(() => fetchMock.mockReset());

  it("開いただけでは、どこにも送らない", () => {
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("キーを伏せて表示し、保存と送信についての注意を書く", () => {
    expect(field("API キー")).toHaveAttribute("type", "password");
    for (const text of [
      /このブラウザにだけ保存し、指定した接続先にだけ送ります/,
      /共用の端末では、キーを保存しないでください/,
      /盤面の情報と会話は、接続先へ送られます/,
    ]) {
      expect(screen.getByText(text)).toBeInTheDocument();
    }
  });

  it("保存を押すまで設定を変えず、押すと保存して閉じる", async () => {
    type("モデル", "model-b");
    expect(useLlmSettings.getState().model).toBe("model-a");
    await press("保存");
    expect(useLlmSettings.getState().model).toBe("model-b");
    expect(onClose).toHaveBeenCalled();
  });

  it("接続先のホストを変えると、入っていたキーを消して入れ直してもらう", async () => {
    await press("OpenRouter");
    expect(field("接続先 URL").value).toBe("https://openrouter.ai/api/v1");
    expect(field("API キー").value).toBe("");
    await press("保存");
    expect(useLlmSettings.getState()).toMatchObject({
      baseUrl: "https://openrouter.ai/api/v1",
      apiKey: "",
    });
  });

  it("使えない接続先では理由を出し、保存もテストもさせない", () => {
    type("接続先 URL", "http://a.example/v1");
    expect(screen.getByText(/接続先は https に限ります/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "保存" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "接続テスト" })).toBeDisabled();
  });

  it("モデルの一覧を取得して選べる", async () => {
    fetchMock.mockResolvedValue(Response.json({ data: [{ id: "model-x" }, { id: "model-y" }] }));
    await press("モデルの一覧を取得");
    expect(screen.getByText("2 個のモデルが見つかりました")).toBeInTheDocument();
  });

  it("一覧を取得できなければ理由を出し、手で入力できる", async () => {
    fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
    await press("モデルの一覧を取得");
    expect(screen.getByRole("alert")).toHaveTextContent("接続できません");
    type("モデル", "manual");
    expect(field("モデル").value).toBe("manual");
  });

  it("接続テストの結果で、tool 対応の設定を合わせる", async () => {
    fetchMock.mockImplementation(async () =>
      Response.json({ choices: [{ message: { content: "はい" }, finish_reason: "stop" }] }),
    );
    expect(field("tool に対応している")).toBeChecked();
    await press("接続テスト");
    expect(screen.getByRole("status")).toHaveTextContent(
      /つながりました.*tool には対応していません/,
    );
    expect(field("tool に対応している")).not.toBeChecked();
    // 手でも切り替えられる
    fireEvent.click(field("tool に対応している"));
    expect(field("tool に対応している")).toBeChecked();
  });

  it("接続テストの失敗を、キーを出さずに伝える", async () => {
    fetchMock.mockResolvedValue(
      Response.json({ error: { message: `bad key ${KEY}` } }, { status: 401 }),
    );
    await press("接続テスト");
    expect(screen.getByRole("alert")).toHaveTextContent("API キーが正しくない");
    expect(document.body.textContent).not.toContain(KEY);
  });

  it("キーを削除できる", async () => {
    await press("保存したキーを削除");
    expect(useLlmSettings.getState().apiKey).toBe("");
    expect(field("API キー").value).toBe("");
  });
});
