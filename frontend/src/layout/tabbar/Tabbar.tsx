import { useRef } from "react";
import type { useTabsStore } from "../../store/tabs";
import { TabItem } from "./TabItem";

interface TabbarProps {
  useStore: typeof useTabsStore;
}

/** Полоса вкладок: активация, закрытие, reorder через pointer events. */
export function Tabbar({ useStore }: TabbarProps) {
  const { tabs, activeTabId, setActiveTab, closeTab, reorderTabs } = useStore();
  const dragIndex = useRef<number | null>(null);

  function handleDragEnter(index: number): void {
    if (dragIndex.current === null || dragIndex.current === index) return;
    reorderTabs(dragIndex.current, index);
    dragIndex.current = index;
  }

  return (
    <div role="tablist" className="flex items-stretch overflow-x-auto border-b border-line bg-bg-raised/40">
      {tabs.map((tab, index) => (
        <TabItem
          key={tab.id}
          tab={tab}
          active={tab.id === activeTabId}
          onActivate={() => setActiveTab(tab.id)}
          onClose={() => closeTab(tab.id)}
          onDragStart={() => (dragIndex.current = index)}
          onDragEnter={() => handleDragEnter(index)}
          onDragEnd={() => (dragIndex.current = null)}
        />
      ))}
    </div>
  );
}
