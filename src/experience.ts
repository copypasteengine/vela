import type { Snapshot } from "./types";

// One interaction contract for every page: maintenance yields to a user edit;
// an explicit scan and replacing runtime resources still require coordination.
export function interactionState(snapshot: Snapshot, busy: string | null) {
  const foregroundScan = snapshot.scan.running && !snapshot.scan.background;
  const backgroundScan = snapshot.scan.running && snapshot.scan.background;
  const routingBusy = busy !== null || snapshot.connection.starting || foregroundScan;
  return {
    foregroundScan,
    backgroundScan,
    routingBusy,
    resourceBusy: routingBusy || backgroundScan,
    canDisconnect: snapshot.connection.connected && !snapshot.connection.starting && busy !== "disconnect",
  };
}

export function connectionNotice(snapshot: Snapshot) {
  return snapshot.connection.routingWarning || snapshot.connection.warning || null;
}

export function maintenanceMessage(snapshot: Snapshot) {
  if (snapshot.scan.running && snapshot.scan.background) return "线路资料正在后台更新，已核验的地区可先使用。";
  if (snapshot.pendingVerifications === 0) return null;
  if (snapshot.scan.background && snapshot.scan.message?.startsWith("检测失败")) return "后台核验暂缓，稍后自动重试。也可在节点页手动核验。";
  return `还有 ${snapshot.pendingVerifications} 条线路待核验，已核验的地区可先使用。`;
}

export function routingNoticeDestination(snapshot: Snapshot): "rules" | "nodes" {
  return snapshot.connection.routingWarning?.includes("条规则") ? "rules" : "nodes";
}
