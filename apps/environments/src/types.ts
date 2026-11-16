export interface Profile {
  id: string;
  name: string;
  mode: "native" | "virtualMachine";
  routeId: string;
  timezone: string;
  language: string;
  browserPath: string;
  workdir: string;
}
export interface Route {
  id: string;
  name: string;
  source: string;
  hops: number;
}
export interface Observation {
  checkedAt: string;
  ip: string;
  country: string;
  source: string;
  status: string;
  detail: string;
}
export interface Session {
  id: string;
  status: string;
  endpoint: string | null;
  browserRunning: boolean;
  terminalRunning: boolean;
  detail: string;
  observation: Observation | null;
}
export interface Snapshot {
  environments: Profile[];
  routes: Route[];
  sessions: Session[];
  corePath: string;
  capabilities: { name: string; status: string; detail: string }[];
  browsers: string[];
}
export const empty: Snapshot = {
  environments: [],
  routes: [],
  sessions: [],
  corePath: "",
  capabilities: [],
  browsers: [],
};
