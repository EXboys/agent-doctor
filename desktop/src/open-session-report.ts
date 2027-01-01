export interface OpenSessionReport {
  runtime: string;
  method: "deep-link" | "terminal" | "app";
  cwd: string;
  target: string;
  detail: string;
  /** Opened at a default location because fallback to other projects was disabled. */
  workspace_unbound?: boolean;
}
