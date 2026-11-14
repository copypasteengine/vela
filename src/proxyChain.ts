import type { NodeView } from "./types";

// Return hops in traffic order, including any existing chain on the entry node.
export function traceProxyChain(node: NodeView | undefined, byName: Map<string, NodeView>) {
  const hops: NodeView[] = [];
  const visited = new Set<string>();
  let current = node;
  while (current) {
    if (visited.has(current.id)) return { hops: [], error: "节点之间形成了循环，请更换入口节点。" };
    visited.add(current.id);
    if (!current.available) return { hops: [], error: `「${current.name}」的来源已停用，请先启用来源。` };
    hops.unshift(current);
    if (!current.dialerProxy) break;
    const next = byName.get(current.dialerProxy);
    if (!next) return { hops: [], error: `找不到前置节点「${current.dialerProxy}」，请重新选择入口。` };
    current = next;
  }
  return { hops, error: null };
}

export function chainDependents(name: string | undefined, nodes: NodeView[]) {
  const blocked = new Set<string>();
  if (!name) return blocked;
  const dependents = new Map<string, string[]>();
  for (const node of nodes) {
    if (!node.dialerProxy) continue;
    const list = dependents.get(node.dialerProxy) ?? [];
    list.push(node.name);
    dependents.set(node.dialerProxy, list);
  }
  const pending = [name];
  for (let index = 0; index < pending.length; index++) {
    const current = pending[index];
    if (blocked.has(current)) continue;
    blocked.add(current);
    pending.push(...(dependents.get(current) ?? []));
  }
  return blocked;
}
