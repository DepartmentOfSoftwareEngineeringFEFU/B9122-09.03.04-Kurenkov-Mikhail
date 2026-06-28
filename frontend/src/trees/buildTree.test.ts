import { describe, it, expect } from "vitest";
import { buildTree } from "./buildTree";

interface Item {
  id: number;
  name: string;
}

describe("buildTree", () => {
  it("returns an empty array for empty input", () => {
    expect(buildTree<Item>([])).toEqual([]);
  });

  it("builds flat leaves sorted alphabetically", () => {
    const items: Item[] = [
      { id: 1, name: "beta" },
      { id: 2, name: "alpha" },
    ];

    expect(buildTree(items)).toEqual([
      { type: "leaf", name: "alpha", fullName: "alpha", item: items[1] },
      { type: "leaf", name: "beta", fullName: "beta", item: items[0] },
    ]);
  });

  it("groups slash-separated names into branches", () => {
    const items: Item[] = [
      { id: 1, name: "strategies/trend_follower/train" },
    ];

    expect(buildTree(items)).toEqual([
      {
        type: "branch",
        name: "strategies",
        path: "strategies",
        children: [
          {
            type: "branch",
            name: "trend_follower",
            path: "strategies/trend_follower",
            children: [
              {
                type: "leaf",
                name: "train",
                fullName: "strategies/trend_follower/train",
                item: items[0],
              },
            ],
          },
        ],
      },
    ]);
  });

  it("sorts branches before leaves at the same level", () => {
    const items: Item[] = [
      { id: 1, name: "zzz" },
      { id: 2, name: "aaa/leaf" },
    ];

    const tree = buildTree(items);

    expect(tree.map((n) => n.type)).toEqual(["branch", "leaf"]);
    expect(tree[0]).toMatchObject({ type: "branch", name: "aaa" });
    expect(tree[1]).toMatchObject({ type: "leaf", name: "zzz" });
  });

  it("merges items sharing a branch prefix", () => {
    const items: Item[] = [
      { id: 1, name: "strategies/a" },
      { id: 2, name: "strategies/b" },
    ];

    const tree = buildTree(items);

    expect(tree).toHaveLength(1);
    expect(tree[0]).toMatchObject({ type: "branch", name: "strategies" });
    if (tree[0].type !== "branch") throw new Error("expected branch");
    expect(tree[0].children.map((c) => c.name)).toEqual(["a", "b"]);
  });

  it("keeps duplicate names as separate leaves", () => {
    const items: Item[] = [
      { id: 1, name: "dup" },
      { id: 2, name: "dup" },
    ];

    const tree = buildTree(items);

    expect(tree).toHaveLength(2);
    expect(tree.every((n) => n.type === "leaf" && n.name === "dup")).toBe(true);
  });

  it("filters out empty segments from double slashes", () => {
    const items: Item[] = [{ id: 1, name: "a//b" }];

    expect(buildTree(items)).toEqual([
      {
        type: "branch",
        name: "a",
        path: "a",
        children: [
          { type: "leaf", name: "b", fullName: "a//b", item: items[0] },
        ],
      },
    ]);
  });
});
