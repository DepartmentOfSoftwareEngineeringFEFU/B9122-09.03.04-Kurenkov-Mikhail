import { createRoot, type Root } from "react-dom/client";
import { createSdk, getStylesheet, type QflowSdk, type WindowContext } from "@qflow/sdk";
import { useEffect, useState } from "react";
import { ReactFlow, Background, Controls, type Node, type Edge } from "@xyflow/react";
import xyflowStyles from "@xyflow/react/dist/style.css?inline";
import { RunWindow } from "../base/RunWindow";
import { loadArtifactJson } from "../base/artifacts";

interface GNode {
  id: string;
  type: string;
  label: string;
  artifact_name?: string;
  number?: number;
}
interface GEdge { source: string; target: string; relation: string }
interface Graph { nodes: GNode[]; edges: GEdge[] }

const RELATION_COLOR: Record<string, string> = {
  produced: "#5fbf6a",
  consumed_by: "#c9a84c",
  started_by: "#6f8fd0",
};

function displayLabel(n: GNode): string {
  return n.type === "artifact_version" && n.artifact_name !== undefined && n.number !== undefined
    ? `${n.artifact_name}:${n.number}`
    : n.label;
}

/** Backward BFS — предки фокус-артефакта (производящий путь). */
function computeProducingPath(g: Graph, focus: string): Set<string> {
  const seeds = g.nodes
    .filter(n => n.type === "artifact_version" && displayLabel(n).startsWith(focus))
    .map(n => n.id);
  if (seeds.length === 0) return new Set();
  const revAdj: Record<string, string[]> = {};
  for (const e of g.edges) {
    (revAdj[e.target] = revAdj[e.target] ?? []).push(e.source);
  }
  const visited = new Set<string>(seeds);
  const queue = [...seeds];
  while (queue.length > 0) {
    const cur = queue.shift()!;
    for (const prev of revAdj[cur] ?? []) {
      if (!visited.has(prev)) { visited.add(prev); queue.push(prev); }
    }
  }
  return visited;
}

/** Двунаправленный BFS — все узлы, связанные с фокусом путём (предки + потомки). */
function computeFocusSet(g: Graph, focus: string): Set<string> | null {
  const seeds = g.nodes
    .filter(n => n.type === "artifact_version" && displayLabel(n).startsWith(focus))
    .map(n => n.id);
  if (seeds.length === 0) return null;
  const adj: Record<string, string[]> = {};
  for (const e of g.edges) {
    (adj[e.source] = adj[e.source] ?? []).push(e.target);
    (adj[e.target] = adj[e.target] ?? []).push(e.source);
  }
  const visited = new Set<string>(seeds);
  const queue = [...seeds];
  while (queue.length > 0) {
    const cur = queue.shift()!;
    for (const next of adj[cur] ?? []) {
      if (!visited.has(next)) { visited.add(next); queue.push(next); }
    }
  }
  return visited;
}

/** Топологические слои (longest-path). */
function computeLayers(nodes: GNode[], edges: GEdge[]): Record<string, number> {
  const adj: Record<string, string[]> = {};
  const predCount: Record<string, number> = {};
  for (const n of nodes) { predCount[n.id] = 0; adj[n.id] = []; }
  for (const e of edges) {
    (adj[e.source] = adj[e.source] ?? []).push(e.target);
    predCount[e.target] = (predCount[e.target] ?? 0) + 1;
  }
  const layers: Record<string, number> = {};
  const queue: string[] = [];
  for (const n of nodes) {
    if (!predCount[n.id]) { layers[n.id] = 0; queue.push(n.id); }
  }
  while (queue.length > 0) {
    const id = queue.shift()!;
    for (const next of adj[id] ?? []) {
      const l = (layers[id] ?? 0) + 1;
      if (layers[next] === undefined || layers[next] < l) layers[next] = l;
      predCount[next]--;
      if (predCount[next] <= 0) queue.push(next);
    }
  }
  for (const n of nodes) { if (layers[n.id] === undefined) layers[n.id] = 0; }
  return layers;
}

/** Barycenter с 4 проходами вперёд/назад — минимизирует пересечения рёбер. */
function orderLayers(
  layers: Record<string, number>,
  edges: GEdge[],
): Record<number, string[]> {
  const byLayer: Record<number, string[]> = {};
  for (const [id, l] of Object.entries(layers)) {
    (byLayer[l] = byLayer[l] ?? []).push(id);
  }
  if (Object.keys(byLayer).length === 0) return byLayer;
  const maxLayer = Math.max(...Object.values(layers));
  const pos: Record<string, number> = {};
  for (let l = 0; l <= maxLayer; l++) {
    (byLayer[l] ?? []).forEach((id, i) => { pos[id] = i; });
  }

  const avg = (ids: string[]) =>
    ids.length === 0 ? 0 : ids.reduce((s, id) => s + (pos[id] ?? 0), 0) / ids.length;

  for (let pass = 0; pass < 4; pass++) {
    // Forward pass: sort by average position of predecessors
    for (let l = 1; l <= maxLayer; l++) {
      const ids = byLayer[l] ?? [];
      ids.sort((a, b) =>
        avg(edges.filter(e => e.target === a).map(e => e.source)) -
        avg(edges.filter(e => e.target === b).map(e => e.source))
      );
      ids.forEach((id, i) => { pos[id] = i; });
      byLayer[l] = ids;
    }
    // Backward pass: sort by average position of successors
    for (let l = maxLayer - 1; l >= 0; l--) {
      const ids = byLayer[l] ?? [];
      ids.sort((a, b) =>
        avg(edges.filter(e => e.source === a).map(e => e.target)) -
        avg(edges.filter(e => e.source === b).map(e => e.target))
      );
      ids.forEach((id, i) => { pos[id] = i; });
      byLayer[l] = ids;
    }
  }
  return byLayer;
}

function buildFlow(
  g: Graph,
  focusSet: Set<string> | null,
  producingPath: Set<string>,
): { nodes: Node[]; edges: Edge[] } {
  const visibleNodes = focusSet ? g.nodes.filter(n => focusSet.has(n.id)) : g.nodes;
  const visibleIds = new Set(visibleNodes.map(n => n.id));
  const visibleEdges = g.edges.filter(e => visibleIds.has(e.source) && visibleIds.has(e.target));

  const layers = computeLayers(visibleNodes, visibleEdges);
  const byLayer = orderLayers(layers, visibleEdges);

  const DX = 160;
  const DY = 110;
  const pos: Record<string, { x: number; y: number }> = {};
  for (const [layerStr, ids] of Object.entries(byLayer)) {
    const layer = Number(layerStr);
    ids.forEach((id, i) => {
      pos[id] = { x: (i - (ids.length - 1) / 2) * DX, y: layer * DY };
    });
  }

  const hasFocus = producingPath.size > 0;

  const nodes: Node[] = visibleNodes.map(n => {
    const label = displayLabel(n);
    const bg = n.type === "run" ? "#5fbf6a" : n.type === "user" ? "#6f8fd0" : "#c9a84c";
    const onPath = !hasFocus || producingPath.has(n.id);
    return {
      id: n.id,
      position: pos[n.id] ?? { x: 0, y: 0 },
      data: { label },
      style: {
        background: bg,
        color: "#0e1117",
        fontSize: 10,
        fontFamily: "monospace",
        padding: "4px 8px",
        borderRadius: 4,
        border: "none",
        minWidth: 110,
        textAlign: "center" as const,
        opacity: onPath ? 1 : 0.2,
      },
    };
  });

  const edges: Edge[] = visibleEdges.map((e, i) => {
    const onPath = !hasFocus || (producingPath.has(e.source) && producingPath.has(e.target));
    return {
      id: `e${i}`,
      source: e.source,
      target: e.target,
      style: {
        stroke: RELATION_COLOR[e.relation] ?? "#666",
        opacity: onPath ? 0.9 : 0.1,
        strokeWidth: onPath ? 2.5 : 1,
      },
      type: "default",
    };
  });

  return { nodes, edges };
}

/** Цветовой режим хоста: следит за классом `.light` на <html> (тема приложения). */
function useHostColorMode(): "light" | "dark" {
  const [light, setLight] = useState(
    () => document.documentElement.classList.contains("light"),
  );
  useEffect(() => {
    const root = document.documentElement;
    const obs = new MutationObserver(() => setLight(root.classList.contains("light")));
    obs.observe(root, { attributes: true, attributeFilter: ["class"] });
    return () => obs.disconnect();
  }, []);
  return light ? "light" : "dark";
}

function DepgraphContent({ sdk, ctx }: { sdk: QflowSdk; ctx: WindowContext }) {
  const [graph, setGraph] = useState<Graph | null>(null);
  const [focus, setFocus] = useState("");
  const colorMode = useHostColorMode();
  // Цвет точек фона в тон --line-strong активной темы (хост наследует переменную в shadow DOM).
  const dotColor = colorMode === "light" ? "rgba(35,32,25,0.18)" : "rgba(236,231,220,0.16)";

  useEffect(() => {
    let cancelled = false;
    const poll = async () => {
      const g = await loadArtifactJson<Graph>(sdk, "ml/depgraph", "graph.json", ctx.runId);
      if (!cancelled && g) setGraph(g);
    };
    void poll();
    const unsub = sdk.events.subscribe(`run/${ctx.runId}`, (ev: unknown) => {
      if ((ev as { kind?: string }).kind === "RunChanged") void poll();
    });
    return () => { cancelled = true; unsub(); };
  }, [sdk, ctx.runId]);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const run = await sdk.getRun(ctx.runId);
        if (!cancelled) setFocus((run.parameters?.focus as string) || "");
      } catch {}
    })();
    return () => { cancelled = true; };
  }, [sdk, ctx.runId]);

  const focusSet = graph && focus ? computeFocusSet(graph, focus) : null;
  const producingPath = graph && focus ? computeProducingPath(graph, focus) : new Set<string>();
  const { nodes, edges } = graph ? buildFlow(graph, focusSet, producingPath) : { nodes: [], edges: [] };

  return (
    <div>
      <div className="font-mono text-[10px] text-ink-faint mb-1 flex gap-3">
        {graph ? <span>{nodes.length} узлов · {edges.length} рёбер</span> : <span>загрузка графа…</span>}
        <span style={{ color: "#5fbf6a" }}>● запуск</span>
        <span style={{ color: "#c9a84c" }}>● версия</span>
        <span style={{ color: "#6f8fd0" }}>● пользователь</span>
        <span style={{ color: "#5fbf6a", opacity: 0.9 }}>— произвёл</span>
        <span style={{ color: "#c9a84c", opacity: 0.5 }}>— потребил</span>
        <span style={{ color: "#6f8fd0", opacity: 0.9 }}>— инициировал</span>
      </div>
      <div style={{ width: "100%", height: 320 }} className="rounded overflow-hidden">
        <ReactFlow
          nodes={nodes}
          edges={edges}
          fitView
          nodesDraggable={false}
          nodesConnectable={false}
          elementsSelectable={false}
          proOptions={{ hideAttribution: true }}
          colorMode={colorMode}
          style={{ background: "transparent" }}
        >
          <Background color={dotColor} gap={24} size={1} />
          <Controls showInteractive={false} />
        </ReactFlow>
      </div>
    </div>
  );
}

let xyflowSheet: CSSStyleSheet | null = null;
function getXyflowSheet(): CSSStyleSheet {
  if (!xyflowSheet) {
    xyflowSheet = new CSSStyleSheet();
    xyflowSheet.replaceSync(xyflowStyles);
  }
  return xyflowSheet;
}

class RfDepgraphWindowElement extends HTMLElement {
  private root?: Root;
  set context(ctx: WindowContext) {
    const shadow = this.shadowRoot ?? this.attachShadow({ mode: "open" });
    shadow.adoptedStyleSheets = [getStylesheet(), getXyflowSheet()];
    const mount = document.createElement("div");
    shadow.replaceChildren(mount);
    this.root = createRoot(mount);
    const sdk = createSdk(ctx);
    this.root.render(
      <RunWindow sdk={sdk} ctx={ctx} title="RF-ATS · Depgraph" renderContent={() => <DepgraphContent sdk={sdk} ctx={ctx} />} />
    );
  }
  disconnectedCallback() { this.root?.unmount(); this.root = undefined; }
}
customElements.define("rf-depgraph-window", RfDepgraphWindowElement);
