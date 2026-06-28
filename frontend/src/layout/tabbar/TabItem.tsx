import { GripVertical, X } from "lucide-react";
import type { Tab } from "../../store/tabs";

interface TabItemProps {
  tab: Tab;
  active: boolean;
  onActivate: () => void;
  onClose: () => void;
  onDragStart: () => void;
  onDragEnter: () => void;
  onDragEnd: () => void;
}

/** Одна вкладка табара: активация кликом, закрытие по ×, drag-handle для reorder. */
export function TabItem({ tab, active, onActivate, onClose, onDragStart, onDragEnter, onDragEnd }: TabItemProps) {
  return (
    <div
      role="tab"
      aria-selected={active}
      aria-label={tab.title}
      onClick={onActivate}
      onPointerDown={onDragStart}
      onPointerEnter={onDragEnter}
      onPointerUp={onDragEnd}
      className={`flex max-w-48 shrink-0 cursor-pointer items-center gap-1.5 border-r border-line px-2 py-1.5
        font-mono text-xs ${active ? "bg-bg text-ink" : "text-ink-dim hover:bg-bg-hover"}`}
    >
      <GripVertical className="size-3 shrink-0 text-ink-faint" />
      <span className="truncate">{tab.title}</span>
      <button
        type="button"
        aria-label="Закрыть вкладку"
        className="ml-1 shrink-0 rounded p-0.5 text-ink-faint hover:bg-bg-hover hover:text-signal"
        onClick={(e) => {
          e.stopPropagation();
          onClose();
        }}
      >
        <X className="size-3" />
      </button>
    </div>
  );
}
