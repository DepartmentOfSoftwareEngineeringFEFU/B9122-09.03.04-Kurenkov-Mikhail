import { useState } from "react";
import { describe, it, expect, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { TreeView } from "./TreeNode";
import { buildTree, type TreeNode } from "../../trees/buildTree";

interface Item {
  id: number;
  name: string;
}

/** Обёртка с локальным `expanded`-состоянием — имитирует стор как источник истины. */
function ControlledTree({
  nodes,
  onSelect,
}: {
  nodes: TreeNode<Item>[];
  onSelect: (item: Item) => void;
}) {
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  return (
    <TreeView
      nodes={nodes}
      onSelect={onSelect}
      keyPrefix="t"
      expanded={expanded}
      onToggle={(key) => setExpanded((e) => ({ ...e, [key]: !e[key] }))}
    />
  );
}

describe("<TreeView>", () => {
  it("renders branches collapsed by default and expands on click", async () => {
    const items: Item[] = [
      { id: 1, name: "strategies/trend_follower/train" },
      { id: 2, name: "strategies/trend_follower/eval" },
      { id: 3, name: "report" },
    ];
    const nodes = buildTree(items);
    const onSelect = vi.fn();

    render(<ControlledTree nodes={nodes} onSelect={onSelect} />);

    expect(screen.getByText("strategies")).toBeInTheDocument();
    expect(screen.queryByText("trend_follower")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "report" })).toBeInTheDocument();

    await userEvent.click(screen.getByText("strategies"));
    expect(screen.getByText("trend_follower")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "train" })).not.toBeInTheDocument();

    await userEvent.click(screen.getByText("trend_follower"));
    const leaf = screen.getByRole("button", { name: "train" });
    await userEvent.click(leaf);
    expect(onSelect).toHaveBeenCalledWith(items[0]);
  });

  it("reflects externally-controlled expanded state by key", () => {
    const items: Item[] = [{ id: 1, name: "strategies/train" }];
    const nodes = buildTree(items);

    // Ветка `strategies` помечена раскрытой в словаре — её дети видны сразу.
    render(
      <TreeView
        nodes={nodes}
        onSelect={vi.fn()}
        keyPrefix="t"
        expanded={{ "t:strategies": true }}
        onToggle={vi.fn()}
      />,
    );
    expect(screen.getByRole("button", { name: "train" })).toBeInTheDocument();
  });

  it("renders nothing for an empty tree", () => {
    const { container } = render(
      <TreeView nodes={[]} onSelect={vi.fn()} keyPrefix="t" expanded={{}} onToggle={vi.fn()} />,
    );
    expect(container).toBeEmptyDOMElement();
  });
});
