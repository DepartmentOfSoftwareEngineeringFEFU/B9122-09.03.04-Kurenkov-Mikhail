export type TreeNode<T> =
  | { type: "leaf"; name: string; fullName: string; item: T }
  | { type: "branch"; name: string; path: string; children: TreeNode<T>[] };

interface Entry<T> {
  segments: string[];
  item: T;
}

function sortNodes<T>(nodes: TreeNode<T>[]): TreeNode<T>[] {
  return nodes.sort((a, b) => {
    if (a.type !== b.type) return a.type === "branch" ? -1 : 1;
    return a.name.localeCompare(b.name);
  });
}

function buildLevel<T extends { name: string }>(entries: Entry<T>[], prefix: string): TreeNode<T>[] {
  const leaves: TreeNode<T>[] = [];
  const groups = new Map<string, Entry<T>[]>();

  for (const { segments, item } of entries) {
    if (segments.length === 0) {
      leaves.push({ type: "leaf", name: "", fullName: item.name, item });
      continue;
    }
    const [head, ...rest] = segments;
    if (rest.length === 0) {
      leaves.push({ type: "leaf", name: head, fullName: item.name, item });
      continue;
    }
    if (!groups.has(head)) groups.set(head, []);
    groups.get(head)!.push({ segments: rest, item });
  }

  const branches: TreeNode<T>[] = Array.from(groups.entries()).map(([name, group]) => {
    const path = prefix ? `${prefix}/${name}` : name;
    return { type: "branch", name, path, children: buildLevel(group, path) };
  });

  return sortNodes([...branches, ...leaves]);
}

/** Группирует элементы по `/`-сегментам имени в дерево; branches идут перед leaves, остальное — по алфавиту. */
export function buildTree<T extends { id: number; name: string }>(items: T[]): TreeNode<T>[] {
  const entries = items.map((item) => ({
    segments: item.name.split("/").filter((s) => s.length > 0),
    item,
  }));
  return buildLevel(entries, "");
}
