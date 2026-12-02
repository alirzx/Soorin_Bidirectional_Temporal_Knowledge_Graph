import type { GraphEdge, GraphNode } from "../api";

type SearchPage = { entities: GraphNode[]; total: number };

export function nextEntityOffset(page: SearchPage, offset: number): number | undefined {
  const next = offset + page.entities.length;
  return page.entities.length > 0 && next < page.total ? next : undefined;
}

export function orderedUniqueEntities(pages: SearchPage[]): GraphNode[] {
  const entities = new Map<string, GraphNode>();
  for (const page of pages) {
    for (const entity of page.entities) {
      if (!entities.has(entity.id)) entities.set(entity.id, entity);
    }
  }
  return [...entities.values()];
}

const internalKey = /^soorin:[a-z_]+:[a-f0-9]{64}$/i;

export function graphEntityLabel(name: string | null | undefined, unnamed: string): string {
  return !name || internalKey.test(name) || name === "Unnamed entity" ? unnamed : name;
}

export function loadedConnectedAlerts(
  focus: string,
  nodes: GraphNode[],
  edges: GraphEdge[],
  at: number | null,
  hideDerived: boolean,
): number {
  const alerts = new Set(nodes
    .filter((node) => node.type_key?.replaceAll("_", "").toLowerCase() === "securityalert")
    .map((node) => node.id));
  const neighbors = new Set<string>();
  for (const edge of edges) {
    if (edge.blocked || (hideDerived && edge.derived)) continue;
    if (at !== null && ((edge.holds_from && Date.parse(edge.holds_from) > at) ||
                        (edge.holds_to && Date.parse(edge.holds_to) <= at))) continue;
    const other = edge.source === focus ? edge.target : edge.target === focus ? edge.source : null;
    if (other !== null && other !== focus && alerts.has(other)) neighbors.add(other);
  }
  return neighbors.size;
}
