import { ActionIcon, CloseButton, Tabs } from "@mantine/core";
import { useEffect } from "react";
import { TILE_SIZE } from "../../../../constants/rendering";
import { useReservedSpace } from "../../layout";
import { type AdvisorTab, startAdvisorSync, useAdvisorStore } from "../../store/advisorStore";
import { startChatSync } from "../../store/chatStore";
import { ChatPanel } from "../ChatPanel";
import { RecommendTab } from "../RecommendTab";
import { StrategyTab } from "../StrategyTab";
import { ThreatTab } from "../ThreatTab";
import { body, header, sidebar } from "./index.css";

const TABS: { value: AdvisorTab; label: string }[] = [
  { value: "recommend", label: "おすすめ" },
  { value: "strategy", label: "戦略" },
  { value: "threat", label: "脅威" },
];

/** 文字を入力している最中か */
const isTyping = (target: EventTarget | null) =>
  target instanceof HTMLElement &&
  (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName));

/** A キーで開閉できるようにします。 */
const useToggleKey = () => {
  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      // 入力の補完などでは、key のないイベントが届くことがある
      if (event.key?.toLowerCase() !== "a" || event.repeat || event.isComposing) return;
      // 設定などの画面を開いているときに閉じると、入力の途中の内容が消える
      if (document.querySelector('[aria-modal="true"]')) return;
      if (event.ctrlKey || event.metaKey || event.altKey || isTyping(event.target)) return;
      const { open, setOpen } = useAdvisorStore.getState();
      setOpen(!open);
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, []);
};

/** 参謀本部を開くボタンコンポーネント。開いている間は出しません。 */
export const AdvisorToggle = () => {
  const open = useAdvisorStore((state) => state.open);
  const setOpen = useAdvisorStore((state) => state.setOpen);
  if (open) return null;
  return (
    <ActionIcon
      variant="default"
      size={TILE_SIZE}
      aria-label="参謀本部を開く"
      title="参謀本部を開く（A）"
      onClick={() => setOpen(true)}
    >
      <svg aria-hidden="true" width="100%" height="100%" viewBox="0 0 32 32">
        {/* 制服の肩章と軍帽の帯を同じ金色で揃える */}
        <path fill="#414b2c" d="M1 31v-4l10-5h10l10 5v4Z" />
        <path fill="#ffca45" d="m2 26 7-3 1 2-7 3Zm28 0-7-3-1 2 7 3Z" />
        <path fill="#bd2921" d="m10 23 5 2v3l-5-2Zm12 0-5 2v3l5-2Z" />
        <path stroke="#ffca45" d="M19 29h7M16 29v1" />
        <path stroke="#ed5140" strokeWidth="2" d="M19 29h2m3 0h2" />
        <path stroke="#84caff" strokeWidth="2" d="M22 29h1" />
        <path fill="#f1aa72" d="M9 15a3 3 0 0 0 0 6h14a3 3 0 0 0 0-6Z" />
        <rect x="8" y="8" width="16" height="17" rx="8" fill="#ffdaab" />
        {/* 斜めの眉と左右に張り出した白ひげで表情を付ける */}
        <path fill="#383025" d="M10 14l5 2v1h-5Zm12 0-5 2v1h5Z" />
        <path stroke="#302334" strokeWidth="2" d="M13 17v1.5m6-1.5v1.5" />
        <path
          fill="#fff9ea"
          stroke="#937659"
          strokeWidth=".6"
          d="M16 20q-3-2-7 3 5 1 7-2 2 3 7 2-4-5-7-3Z"
        />
        {/* 帽体を頭より広くし、ひさしを額に重ねる */}
        <path fill="#697542" stroke="#30371f" d="M6 11 2 7Q0 4 6 3L16 1l10 2q6 1 4 4l-4 4Z" />
        <path fill="#211e18" d="M6 9h20v3q-10 5-20 0Z" />
        <path fill="#a9231c" d="M6 7h20v3H6Z" />
        <path
          fill="#ffca45"
          d="M6 9h20v2H6Zm10-7 1 2.3 2.6.2-2 1.7.7 2.5L16 7.3l-2.3 1.4.7-2.5-2-1.7 2.6-.2Z"
        />
      </svg>
    </ActionIcon>
  );
};

/**
 * 参謀本部のサイドバーコンポーネント
 * おすすめ、戦略、脅威の 3 つの欄を切り替えて表示します。
 * 閉じている間も、盤面の見張りと A キーの受け付けのために置いておきます。
 */
export const AdvisorSidebar = () => {
  const open = useAdvisorStore((state) => state.open);
  const tab = useAdvisorStore((state) => state.tab);
  const setOpen = useAdvisorStore((state) => state.setOpen);
  const setTab = useAdvisorStore((state) => state.setTab);

  const { bottom } = useReservedSpace();
  useEffect(startAdvisorSync, []);
  useEffect(startChatSync, []);
  useToggleKey();

  if (!open) return null;

  return (
    <aside aria-label="参謀本部" className={bottom > 0 ? sidebar.bottom : sidebar.right}>
      <div className={header}>
        <Tabs value={tab} onChange={(value) => value && setTab(value as AdvisorTab)}>
          <Tabs.List grow>
            {TABS.map(({ value, label }) => (
              <Tabs.Tab key={value} value={value}>
                {label}
              </Tabs.Tab>
            ))}
          </Tabs.List>
        </Tabs>
        <CloseButton
          aria-label="参謀本部を閉じる"
          title="参謀本部を閉じる（A）"
          onClick={() => setOpen(false)}
        />
      </div>
      <div className={body}>
        {tab === "recommend" && <RecommendTab />}
        {tab === "strategy" && <StrategyTab />}
        {tab === "threat" && <ThreatTab />}
      </div>
      <ChatPanel />
    </aside>
  );
};
