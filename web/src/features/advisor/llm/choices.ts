/**
 * @file choices.ts
 * @description 会話の選択肢。LLM が出したものの検証と、エンジンの情報から出す定型のもの。
 */
import type { AdvisorTab, AdvisorTarget } from "../store/advisorStore";
import type { DelegatedMove, DelegationOutcome } from "../store/executionStore";

export type Choice =
  | { kind: "question"; label: string; prompt: string }
  | { kind: "compare"; label: string; moveIds: readonly string[] }
  /** 欄を切り替えるだけ。LLM を呼ばない */
  | { kind: "show"; label: string; tab: AdvisorTab; moveId: string | null };

const MIN_CHOICES = 2;
const MAX_CHOICES = 4;
const TABS: AdvisorTab[] = ["recommend", "strategy"];

const asText = (value: unknown) => (typeof value === "string" ? value.trim() : "");

const parseChoice = (raw: unknown, knownMoves: ReadonlySet<string>): Choice | null => {
  if (!raw || typeof raw !== "object") return null;
  const { kind, label: rawLabel, prompt, move_ids, tab, move_id } = raw as Record<string, unknown>;
  const label = asText(rawLabel);
  if (!label) return null;
  switch (kind) {
    case "question":
      return { kind, label, prompt: asText(prompt) || label };
    case "compare": {
      const moveIds = Array.isArray(move_ids) ? move_ids.map(asText) : [];
      const allKnown = moveIds.length >= 2 && moveIds.every((id) => knownMoves.has(id));
      return allKnown ? { kind, label, moveIds } : null;
    }
    case "show": {
      const target = TABS.find((candidate) => candidate === tab);
      const moveId = asText(move_id) || null;
      if (!target || (moveId && !knownMoves.has(moveId))) return null;
      return { kind, label, tab: target, moveId };
    }
    default:
      return null;
  }
};

/**
 * LLM が出した選択肢のうち、使えるものを返します。
 * エンジンが返していない手を含むものは捨て、2 個に満たなければ `fallback` で補います。
 */
export const acceptChoices = (
  raw: unknown,
  knownMoves: ReadonlySet<string>,
  fallback: Choice[],
): Choice[] => {
  const listed = (raw as { choices?: unknown } | null)?.choices;
  const accepted: Choice[] = [];
  const add = (choice: Choice | null) => {
    if (choice && !accepted.some(({ label }) => label === choice.label)) accepted.push(choice);
  };
  if (Array.isArray(listed)) for (const item of listed) add(parseChoice(item, knownMoves));
  for (const choice of fallback) if (accepted.length < MIN_CHOICES) add(choice);
  return accepted.slice(0, MAX_CHOICES);
};

const ask = (label: string, prompt: string = label): Choice => ({
  kind: "question",
  label,
  prompt,
});
const show = (label: string, tab: AdvisorTab): Choice => ({
  kind: "show",
  label,
  tab,
  moveId: null,
});

/** 見ている欄と選んでいる対象に合わせた、定型の選択肢。 */
export const defaultChoices = (tab: AdvisorTab, target: AdvisorTarget | null): Choice[] => {
  switch (target?.kind) {
    case "move":
      return [
        ask("おすすめと比べて", "この手を、おすすめの手と比べてください。"),
        ask("この手の危険は？", "この手を打つと、次の敵手番にどんな危険がありますか？"),
      ];
    case "capture":
      return [
        ask(
          "ここを取る利点は？",
          "この拠点を取ると、何がよくなりますか？ おすすめの一覧に入っているかも教えてください。",
        ),
        ask("取るのに足りないものは？", "この拠点を取るのに、足りない戦力はありますか？"),
      ];
    case "defense":
      return [
        ask("ここは危ない？", "この拠点は、敵に取られそうですか？"),
        ask("失うとどうなる？", "この拠点を失うと、何が困りますか？"),
      ];
    case "unit":
      return [
        ask("なぜ危ない？", "この部隊は、なぜ危ないのですか？"),
        ask("どうすれば助かる？", "この部隊を守るには、どうすればよいですか？"),
      ];
  }
  switch (tab) {
    case "recommend":
      return [
        ask("なぜこの手？", "この手がおすすめなのはなぜですか？"),
        ask("ほかの候補との違いは？", "おすすめの手と、ほかの候補の違いを教えてください。"),
        show("いま危ない部隊は？", "strategy"),
      ];
    case "strategy":
      return [
        ask(
          "どこを攻めればいい？",
          "この手番は、どこを攻めればよいですか？ 理由も教えてください。",
        ),
        ask("次に狙う拠点は？", "次に狙うとよい拠点と、その理由を教えてください。"),
        ask(
          "守りは足りている？",
          "自軍の拠点の守りは足りていますか？ 次の敵手番で一番危ない部隊も教えてください。",
        ),
        ask("この方針をどう思う？", "おすすめの方針への、あなたの見立てを聞かせてください。"),
      ];
  }
};

/** 任せて打った手を総括させる選択肢。押されたときだけ LLM を呼ぶ */
export const summaryChoice = (
  log: DelegatedMove[],
  outcome: DelegationOutcome | null,
): Choice | null => {
  if (log.length === 0) return null;
  const lines = log.map(({ label, reason, destroyed: { enemies, own } }, i) => {
    const results = [
      ...(enemies.length > 0 ? [`敵の ${enemies.join("、")} を撃破`] : []),
      ...(own.length > 0 ? [`自軍の ${own.join("、")} を失った`] : []),
    ];
    return `${i + 1}. ${label}（${[reason, ...results].filter(Boolean).join(" ")}）`;
  });
  const ending = outcome === "done" ? "" : "\n手番の途中で止めたので、まだ打てる手が残っています。";
  return ask(
    "この手番をまとめて",
    `この手番に任せて、次の順に打ちました。\n${lines.join("\n")}${ending}\n` +
      "何をねらった手番だったかをまとめ、次の敵手番で気を付けることを教えてください。",
  );
};
