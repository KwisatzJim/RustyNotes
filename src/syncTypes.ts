export interface RefreshSummary {
  added: number;
  updated: number;
  local_preserved: number;
  conflicts: number;
  unchanged: number;
  locally_deleted: number;
  server_missing: number;
  server_trashed: number;
  read_only_edits: number;
}
export interface SyncSummary {
  refresh: RefreshSummary;
  uploaded: number;
  created: number;
  uploads_deferred: number;
  upload_issues: { id: number; title: string; message: string }[];
}
export interface ConflictSummary { id: number; local_id: number; title: string; resolution: string | null }
export type ResolutionChoice = "keep_local" | "use_server" | "keep_both";
