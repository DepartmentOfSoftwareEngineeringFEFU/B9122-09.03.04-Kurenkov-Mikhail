import { ChevronDown, ChevronRight } from "lucide-react";
import type { TreeNode } from "../../trees/buildTree";

interface TreeViewProps<T extends { id: number; name: string }> {
  nodes: TreeNode<T>[];
  onSelect: (item: T) => void;
  /** Префикс ключа раскрытости (напр. `"tasks"`/`"artifacts"`) — разводит
   * одноимённые ветки разных секций в общем `expanded`-словаре. */
  keyPrefix: string;
  /** Словарь раскрытых веток (источник истины — стор). */
  expanded: Record<string, boolean>;
  /** Переключает раскрытость ветки по её ключу. */
  onToggle: (key: string) => void;
  depth?: number;
}

/** Рекурсивный рендер `TreeNode<T>` из `buildTree`: branches — сворачиваемые заголовки
 * (раскрытость хранится снаружи, поэтому переживает размонтирование), leaves —
 * кликабельные кнопки. */
export function TreeView<T extends { id: number; name: string }>({
  nodes,
  onSelect,
  keyPrefix,
  expanded,
  onToggle,
  depth = 0,
}: TreeViewProps<T>) {
  if (nodes.length === 0) return null;

  return (
    <ul style={{ paddingLeft: depth === 0 ? 0 : 12 }}>
      {nodes.map((node) =>
        node.type === "branch" ? (
          <TreeBranch
            key={node.path}
            node={node}
            onSelect={onSelect}
            keyPrefix={keyPrefix}
            expanded={expanded}
            onToggle={onToggle}
            depth={depth}
          />
        ) : (
          <li key={node.item.id}>
            <button
              type="button"
              className="block w-full truncate rounded px-1 py-0.5 text-left font-mono text-xs
                text-ink hover:bg-bg-hover hover:text-signal"
              onClick={() => onSelect(node.item)}
            >
              {node.name || node.fullName}
            </button>
          </li>
        ),
      )}
    </ul>
  );
}

interface TreeBranchProps<T extends { id: number; name: string }> {
  node: Extract<TreeNode<T>, { type: "branch" }>;
  onSelect: (item: T) => void;
  keyPrefix: string;
  expanded: Record<string, boolean>;
  onToggle: (key: string) => void;
  depth: number;
}

/** Заголовок ветки: раскрытость берётся из внешнего `expanded` по ключу
 * `${keyPrefix}:${node.path}` и переключается через `onToggle`. */
function TreeBranch<T extends { id: number; name: string }>({
  node,
  onSelect,
  keyPrefix,
  expanded,
  onToggle,
  depth,
}: TreeBranchProps<T>) {
  const key = `${keyPrefix}:${node.path}`;
  const open = expanded[key] ?? false;

  return (
    <li>
      <button
        type="button"
        className="flex w-full items-center gap-1 rounded px-1 py-0.5 text-left font-mono text-[11px]
          text-ink-dim hover:bg-bg-hover hover:text-signal"
        onClick={() => onToggle(key)}
      >
        {open ? <ChevronDown className="size-3 shrink-0" /> : <ChevronRight className="size-3 shrink-0" />}
        {node.name}
      </button>
      {open && (
        <TreeView
          nodes={node.children}
          onSelect={onSelect}
          keyPrefix={keyPrefix}
          expanded={expanded}
          onToggle={onToggle}
          depth={depth + 1}
        />
      )}
    </li>
  );
}
