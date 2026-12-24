// Mirror of crates/proto/src/space.rs.

export interface State {
  home: string;
  scan: Scan | null;
  scan_error: string | null;
  /** Newest first. */
  scans: Scanned[];
  clean: Clean;
}
export interface Scan {
  root: string;
  started: number;
  files: number;
  folders: number;
  bytes: number;
  expected: number | null;
}
export interface Scanned {
  root: string;
  at: number;
  took_ms: number;
  bytes: number;
  files: number;
  folders: number;
  denied: number;
}
export interface Rest {
  count: number;
  bytes: number;
}
export interface Folder {
  path: string;
  scan: Scanned;
  bytes: number;
  files: number;
  folders: number;
  /** Largest first. */
  entries: Entry[];
  other_folders: Rest;
  other_files: Rest;
  denied: string[];
}
export interface Entry {
  name: string;
  kind: "folder" | "file" | "drive" | "denied";
  bytes: number;
  files: number;
  inside: number[];
}
export interface Clean {
  found: Found | null;
  work: Work | null;
  plan: PlanInfo | null;
  result: Removed | null;
  error: string | null;
}
export interface Found {
  at: number;
  days: number;
  groups: Group[];
  manual: Manual[];
}
export interface Group {
  id: string;
  name: string;
  place: string;
  after: string;
  preselect: boolean;
  items: number;
  files: number;
  bytes: number;
  left_out: number;
}
export interface Manual {
  name: string;
  about: string;
  command: string;
  bytes: number | null;
}
export interface Work {
  step: "looking" | "dry_run" | "removing";
  files: number;
  bytes: number;
  of_files: number | null;
}
export interface PlanInfo {
  id: number;
  groups: string[];
  days: number;
  items: number;
  files: number;
  bytes: number;
  shared: number;
}
export interface PlanPage {
  items: PlanItem[];
  total: number;
  left_out: Kept[];
  left_out_total: number;
}
export interface PlanItem {
  number: number;
  group: string;
  path: string;
  files: number;
  bytes: number;
  last_used: number | null;
}
export interface Kept {
  path: string;
  why: string;
}
export interface Removed {
  at: number;
  items: number;
  files: number;
  freed: number;
  cancelled: boolean;
  kept: Kept[];
  kept_total: number;
}

export type Req =
  | { do: "state" }
  | { do: "folder"; path: string | null }
  | { do: "scan"; path: string | null }
  | { do: "cancel_scan" }
  | { do: "look"; days: number }
  | { do: "dry_run"; groups: string[]; days: number }
  | { do: "plan"; id: number; from: number }
  | { do: "drop_plan" }
  | { do: "remove"; id: number; skip: number[] }
  | { do: "cancel_clean" };
export type Reply =
  | { is: "state"; data: State }
  | { is: "folder"; data: Folder | null }
  | { is: "plan"; data: PlanPage }
  | { is: "done" };
