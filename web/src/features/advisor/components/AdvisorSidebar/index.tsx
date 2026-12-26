import { Button, CloseButton, Tabs } from "@mantine/core";
import { useEffect } from "react";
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
      if (event.key.toLowerCase() !== "a" || event.repeat || event.isComposing) return;
      if (event.ctrlKey || event.metaKey || event.altKey || isTyping(event.target)) return;
      const { open, setOpen } = useAdvisorStore.getState();
      setOpen(!open);
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, []);
};

/** 助言を開くボタンコンポーネント。開いている間は出しません。 */
export const AdvisorToggle = () => {
  const open = useAdvisorStore((state) => state.open);
  const setOpen = useAdvisorStore((state) => state.setOpen);
  if (open) return null;
  return (
    <Button variant="default" size="sm" title="助言を開く（A）" onClick={() => setOpen(true)}>
      助言を開く
    </Button>
  );
};

/**
 * 助言サイドバーコンポーネント
 * おすすめ、戦略、脅威の 3 つの欄を切り替えて表示します。
 * 閉じている間も、盤面の見張りと A キーの受け付けのために置いておきます。
 */
export const AdvisorSidebar = () => {
  const open = useAdvisorStore((state) => state.open);
  const tab = useAdvisorStore((state) => state.tab);
  const setOpen = useAdvisorStore((state) => state.setOpen);
  const setTab = useAdvisorStore((state) => state.setTab);

  useEffect(startAdvisorSync, []);
  useEffect(startChatSync, []);
  useToggleKey();

  if (!open) return null;

  return (
    <aside aria-label="助言" className={sidebar}>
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
          aria-label="助言を閉じる"
          title="助言を閉じる（A）"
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
