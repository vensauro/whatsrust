// Shapes of the pilot's JSON API (the *_json functions in src/web.rs).

export interface Project { id: string; name: string; automation?: number | null; configured?: boolean }

export type AiMode = "cloud" | "local" | "off";

export interface Chat {
  jid: string;
  name: string | null;
  is_group: boolean;
  last_message_at: number | null;
  intent: string | null;
  unread: number;
  project_id: string | null;
  project_source: string | null;
  suggested: { id: string; confidence: number | null } | null;
  summary: string | null;
  triaged: boolean;
  /** A reply draft waits for the owner. */
  has_draft: boolean;
  ai_off: boolean;
  /** Which AI may read it; `only_local`: no chat may use the cloud one. */
  ai: AiMode;
  only_local: boolean;
}

export interface Inbox {
  missed: Chat[];
  groups: { project: Project | null; chats: Chat[] }[];
  ai_off: Chat[];
  /** Not dismissed yet; `last_failed_id` is the newest one. */
  failed_sends_24h: number;
  last_failed_id: number;
}

export interface Message {
  id: string;
  from_me: boolean;
  sender: string;
  kind: string;
  text: string | null;
  transcript: string | null;
  ts: number;
  edited: boolean;
  revoked: boolean;
}

export interface OpenItem { kind: string; who?: string | null; text: string }

export interface Summary {
  text: string;
  open_items: OpenItem[];
  intent: string | null;
  full: boolean;
  model: string;
  last_message_ts: number;
  versions: number;
}

export interface Draft {
  id: number;
  text: string;
  instruction: string | null;
  created_at: number;
  file: { name: string; size: string } | null;
  request_id: number | null;
}

export interface ClientRequest {
  id: number;
  jid: string;
  name: string | null;
  text: string;
  due: string | null;
  late: boolean;
  status: string;
  label: string;
  open: boolean;
  created_at: number;
  closed_at: number | null;
}

export interface Job {
  id: number;
  kind: string;
  /** What starts this kind of job on WhatsApp: ask, pr, do, ... */
  command: string;
  /** For a /do job, the folder. */
  project: Project;
  agent: string;
  chat_jid: string | null;
  chat_name: string | null;
  requested_by: string;
  question: string;
  parent_id: number | null;
  has_session: boolean;
  status: string;
  reply: string | null;
  notes: string | null;
  error: string | null;
  draft_id: number | null;
  created_at: number;
  started_at: number | null;
  finished_at: number | null;
  branch: string | null;
  /** One URL per line: a job on several repositories opens one for each. */
  pr_url: string | null;
  test_status: string | null;
  request_id: number | null;
}

export interface JobEvent { id: number; ts: number; kind: string; text: string }
export interface AgentProject { id: string; name: string; agent: string; fix: boolean; base: string }

/** `runs`: the agent for /do, if any. `own`: an entry of [[folders]], not requests.files_dir. */
export interface Folder { id: string; path: string; agent: string | null; runs: string | null; own: boolean }

export interface ChatData {
  chat: Chat;
  project_confidence: number | null;
  summary: Summary | null;
  messages: Message[];
  draft: Draft | null;
  requests: ClientRequest[];
  projects: Project[];
  agent: string | null;
  fix: boolean;
  jobs: Job[];
}

export interface Recap { text: string; open_items: OpenItem[]; since: number; messages: number; total: number }
export interface DigestChat extends Chat { attention: boolean; project: Project | null; open_items: OpenItem[] }
export interface Digest { needs: number; chats: DigestChat[] }

export interface AuditEntry {
  id: number;
  ts: number;
  kind: string;
  chat_jid: string | null;
  chat_name: string | null;
  // Free-form, one shape per kind.
  detail: Record<string, any> | null;
}
export interface AuditPage { entries: AuditEntry[]; kinds: { kind: string; count: number }[] }

export interface UsageDay { day: string; calls: number; prompt_tokens: number; completion_tokens: number; usd: number }
export interface Usage { today: UsageDay; max_daily_tokens: number; max_daily_usd: number; priced: boolean; days: UsageDay[] }

export interface ProjectSettings {
  id: string; name: string; description: string | null; workdir: string; automation: number;
  chats: string[]; labels: string[]; keywords: string[]; agent: string | null;
  pr: boolean; pr_base: string; test_command: string | null; brief: string | null;
}
export interface SenderSettings { jid: string; name: string | null; allow: string[] }
export interface AgentSettings {
  id: string; kind: string; model: string | null; timeout_secs: number; api_key_env: string | null; command: string | null;
  permissions: string;
}
export interface Settings {
  config_path: string | null;
  config_error: string | null;
  editable: boolean;
  commands: string[];
  agent_kinds: string[];
  pilot: { whatsrust_url: string; bind: string; db: string; owner_jids: string[]; ui_token: boolean };
  ingest: { backfill_days: number };
  triage: {
    enabled: boolean; debounce_secs: number; confidence_threshold: number; max_age_hours: number;
    context_messages: number; include_groups: boolean; classify_unassigned: boolean;
  };
  llm: {
    base_url: string; model: string; api_key_env: string; key_found: boolean; reasoning_effort: string | null;
    max_daily_tokens: number; max_daily_usd: number; priced: boolean; timeout_secs: number;
  };
  local: {
    enabled: boolean; only: boolean; thinking: boolean; base_url: string; model: string; api_key_env: string | null;
    timeout_secs: number; video: boolean; video_frames: number; video_language: string | null;
  };
  projects: ProjectSettings[];
  folders: Folder[];
  trash_dir: string;
  senders: SenderSettings[];
  agents: AgentSettings[];
  jobs: { worktree_dir: string; max_concurrent: number; ask_timeout_secs: number; fix_timeout_secs: number };
  assistant: { enabled: boolean; offer_drafts: boolean };
  morning: { enabled: boolean; time: string; weekends: boolean };
  requests: { enabled: boolean; files_dir: string };
}
