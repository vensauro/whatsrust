//! `pilot.toml`: loading, defaults and validation.
//!
//! The whole file is parsed and validated up front. Senders and agents are only acted on
//! from phase 4, hence the dead-code allowance.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{bail, Context, Result};
use serde::Deserialize;

/// Commands a sender can be allowed to run.
pub const COMMANDS: &[&str] = &["resume", "digest", "draft", "ask", "pr", "tag", "jobs", "cancel"];

/// Agent adapters the pilot knows how to drive.
pub const AGENT_KINDS: &[&str] = &["claude", "codex", "agy", "generic"];

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub pilot: PilotSection,
    #[serde(default)]
    pub ingest: IngestSection,
    #[serde(default)]
    pub triage: TriageSection,
    #[serde(default)]
    pub llm: LlmSection,
    #[serde(default)]
    pub local: LocalSection,
    #[serde(default)]
    pub senders: Vec<Sender>,
    #[serde(default)]
    pub projects: Vec<Project>,
    /// Folders open to the assistant's file tools and to `/do`, besides `requests.files_dir`.
    #[serde(default)]
    pub folders: Vec<Folder>,
    #[serde(default)]
    pub agents: Vec<Agent>,
    /// Contacts and groups the pilot acts on by itself: each request is routed to one of
    /// their projects and answered by an agent, as a draft.
    #[serde(default)]
    pub trusted: Vec<Trusted>,
    #[serde(default)]
    pub jobs: JobsSection,
    #[serde(default)]
    pub assistant: AssistantSection,
    #[serde(default)]
    pub requests: RequestsSection,
    #[serde(default)]
    pub morning: MorningSection,
    /// Folder of the config file; `.env` is looked up here (then in the working directory).
    #[serde(skip)]
    pub base_dir: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PilotSection {
    /// Base URL of the whatsrust daemon API, e.g. `http://127.0.0.1:7270`.
    #[serde(default = "default_whatsrust_url")]
    pub whatsrust_url: String,
    /// Environment variable holding the daemon's API token (`WHATSRUST_API_TOKEN`).
    #[serde(default = "default_whatsrust_token_env")]
    pub whatsrust_token_env: String,
    /// Pilot database path (relative paths resolve against the config file's folder).
    #[serde(default = "default_db")]
    pub db: PathBuf,
    /// Address the web UI listens on.
    #[serde(default = "default_bind")]
    pub bind: String,
    /// Environment variable holding the web UI token; required when `bind` is not loopback.
    pub ui_token_env: Option<String>,
    /// The owner's own JIDs (phone JID and, if known, LID). Used to mark messages as from-me.
    pub owner_jids: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IngestSection {
    /// How far back to import history and keep it in sync. After a longer stop the pilot goes back
    /// to the last message it had.
    #[serde(default = "default_backfill_days")]
    pub backfill_days: u32,
    /// Seconds without any SSE data (heartbeats included) before reconnecting.
    #[serde(default = "default_stream_idle_secs")]
    pub stream_idle_secs: u64,
    /// How often to re-read history while streaming, to catch WhatsApp history sync.
    #[serde(default = "default_resync_secs")]
    pub resync_secs: u64,
}

impl Default for IngestSection {
    fn default() -> Self {
        Self {
            backfill_days: default_backfill_days(),
            stream_idle_secs: default_stream_idle_secs(),
            resync_secs: default_resync_secs(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TriageSection {
    /// Run automatic triage (summary, project, intent) on new messages.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Wait this long after a chat's last message before triaging it (bursts become one call).
    #[serde(default = "default_debounce_secs")]
    pub debounce_secs: u64,
    /// Below this confidence the AI's project guess is only a suggestion; the chat stays Unassigned.
    #[serde(default = "default_confidence_threshold")]
    pub confidence_threshold: f64,
    /// Chats idle longer than this are not triaged automatically (only on demand).
    #[serde(default = "default_max_age_hours")]
    pub max_age_hours: u64,
    /// Messages given to the model for a full summary.
    #[serde(default = "default_context_messages")]
    pub context_messages: usize,
    /// Re-summarize from scratch after this many messages, to correct drift.
    #[serde(default = "default_full_resummary_every")]
    pub full_resummary_every: i64,
    /// Triage group chats too.
    #[serde(default = "default_true")]
    pub include_groups: bool,
    /// Triage chats that belong to no project (needed to classify them).
    #[serde(default = "default_true")]
    pub classify_unassigned: bool,
}

impl Default for TriageSection {
    fn default() -> Self {
        Self {
            enabled: true,
            debounce_secs: default_debounce_secs(),
            confidence_threshold: default_confidence_threshold(),
            max_age_hours: default_max_age_hours(),
            context_messages: default_context_messages(),
            full_resummary_every: default_full_resummary_every(),
            include_groups: true,
            classify_unassigned: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LlmSection {
    /// OpenAI-compatible endpoint (`<base_url>/chat/completions`).
    #[serde(default = "default_llm_base_url")]
    pub base_url: String,
    /// Environment variable (or `.env` entry) holding the API key.
    #[serde(default = "default_llm_api_key_env")]
    pub api_key_env: String,
    #[serde(default = "default_llm_model")]
    pub model: String,
    /// Hard daily cap on tokens (prompt + completion) for automatic triage. Always enforced.
    #[serde(default = "default_max_daily_tokens")]
    pub max_daily_tokens: u64,
    /// Hard daily cap in USD. Enforced only when both prices below are set.
    #[serde(default = "default_max_daily_usd")]
    pub max_daily_usd: f64,
    /// USD per million prompt tokens, from your provider's price list.
    #[serde(default)]
    pub price_in_per_mtok: Option<f64>,
    /// USD per million completion tokens.
    #[serde(default)]
    pub price_out_per_mtok: Option<f64>,
    #[serde(default = "default_llm_timeout")]
    pub timeout_secs: u64,
    /// Optional `reasoning_effort` sent to the endpoint (e.g. `"low"` for Gemini thinking
    /// models, to keep triage cheap). Omitted when unset.
    #[serde(default)]
    pub reasoning_effort: Option<String>,
}

impl Default for LlmSection {
    fn default() -> Self {
        Self {
            base_url: default_llm_base_url(),
            api_key_env: default_llm_api_key_env(),
            model: default_llm_model(),
            max_daily_tokens: default_max_daily_tokens(),
            max_daily_usd: default_max_daily_usd(),
            price_in_per_mtok: None,
            price_out_per_mtok: None,
            timeout_secs: default_llm_timeout(),
            reasoning_effort: None,
        }
    }
}

/// The model on this computer (LM Studio, Unsloth, llama.cpp, Ollama), for local-only chats and
/// for describing videos.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalSection {
    #[serde(default)]
    pub enabled: bool,
    /// Use no cloud AI at all: every chat is local-only, new ones too, and agents are off.
    /// Without `enabled` nothing is read by any model.
    #[serde(default)]
    pub only: bool,
    /// OpenAI-compatible endpoint. Must be on this computer.
    #[serde(default = "default_local_base_url")]
    pub base_url: String,
    #[serde(default = "default_local_model")]
    pub model: String,
    /// Environment variable (or `.env` entry) with the server's API key, if it wants one.
    #[serde(default)]
    pub api_key_env: Option<String>,
    #[serde(default = "default_local_timeout")]
    pub timeout_secs: u64,
    /// Let the model think before it answers: more reliable, several times slower on the CPU.
    #[serde(default)]
    pub thinking: bool,
    /// Describe received videos with this model, in every chat with AI on.
    #[serde(default = "default_true")]
    pub video: bool,
    /// Pictures taken from each video, at most.
    #[serde(default = "default_video_frames")]
    pub video_frames: u32,
    /// Language of the descriptions, e.g. `"Portuguese"`.
    #[serde(default)]
    pub video_language: Option<String>,
}

impl Default for LocalSection {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: default_local_base_url(),
            model: default_local_model(),
            api_key_env: None,
            timeout_secs: default_local_timeout(),
            thinking: false,
            only: false,
            video: true,
            video_frames: default_video_frames(),
            video_language: None,
        }
    }
}

fn default_local_base_url() -> String {
    "http://127.0.0.1:1234/v1".into()
}
fn default_local_model() -> String {
    "google/gemma-4-e4b".into()
}
fn default_local_timeout() -> u64 {
    600
}
fn default_video_frames() -> u32 {
    8
}

/// Whether an `http://` URL points at this computer.
fn is_loopback_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else { return false };
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    if let Ok(addr) = authority.parse::<SocketAddr>() {
        return addr.ip().is_loopback();
    }
    let host = match authority.rsplit_once(':') {
        Some((h, port)) if port.parse::<u16>().is_ok() => h,
        _ => authority,
    };
    host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

impl LlmSection {
    /// Cost of a call in USD, when prices are configured.
    pub fn cost_usd(&self, prompt_tokens: u64, completion_tokens: u64) -> Option<f64> {
        Some(
            prompt_tokens as f64 / 1e6 * self.price_in_per_mtok?
                + completion_tokens as f64 / 1e6 * self.price_out_per_mtok?,
        )
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sender {
    pub jid: String,
    #[serde(default)]
    pub name: Option<String>,
    pub allow: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub id: String,
    pub name: String,
    /// One or two sentences for the classifier: what the project is and who talks about it.
    #[serde(default)]
    pub description: Option<String>,
    pub workdir: PathBuf,
    /// Git repositories inside `workdir` (relative paths) when the project spans several;
    /// `workdir` itself then need not be a repository. Agents get one worktree per repo.
    #[serde(default)]
    pub repos: Vec<PathBuf>,
    /// Run agent jobs inside WSL: `workdir` is a `\\wsl.localhost\<distro>\...` path, the
    /// worktrees are made by the distro's git under `jobs.wsl_worktree_dir` and the agent CLI
    /// runs there (its Linux install and login).
    #[serde(default)]
    pub wsl: bool,
    /// Paths inside `workdir` linked (symlinks, not copies) into every job checkout, e.g.
    /// `node_modules` or `.env`, so the agent can run the project's own scripts. WSL only.
    #[serde(default)]
    pub link: Vec<PathBuf>,
    /// Context file inside `workdir`, used for reply drafts.
    #[serde(default)]
    pub brief: Option<PathBuf>,
    /// Chats that always belong to this project.
    #[serde(default)]
    pub chats: Vec<String>,
    /// WhatsApp labels that imply this project.
    #[serde(default)]
    pub labels: Vec<String>,
    /// Hints for the classifier.
    #[serde(default)]
    pub keywords: Vec<String>,
    /// 0 = store only, 1 = tag + summary, 2 = + drafts, 3 = + read-only agent answers.
    #[serde(default = "default_automation")]
    pub automation: u8,
    /// Agent id used for `/ask` and `/pr`.
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub pr: PrSettings,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_base_branch")]
    pub base: String,
    /// Base branch of single `repos` that do not use `base`: `{ backend = "production" }`.
    #[serde(default)]
    pub bases: BTreeMap<String, String>,
    /// Optional test command run in the worktree before opening a PR.
    #[serde(default)]
    pub test_command: Option<String>,
}

impl Default for PrSettings {
    fn default() -> Self {
        Self { enabled: false, base: default_base_branch(), bases: BTreeMap::new(), test_command: None }
    }
}

impl PrSettings {
    /// The base branch of a repository of the project: one of its `repos`, or "" for the project itself.
    pub fn base_of(&self, repo: &str) -> &str {
        self.bases.get(repo).unwrap_or(&self.base)
    }
}

/// What an agent may do in the jobs the owner asked for and in those of `[[trusted]]` chats.
/// Every other job is read-only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Permissions {
    /// Read files only.
    Read,
    /// The CLI's own auto mode decides, command by command, what is safe to run.
    Auto,
    /// No permission checks at all.
    Full,
}

impl Permissions {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Auto => "auto",
            Self::Full => "full",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    pub id: String,
    /// Adapter: one of [`AGENT_KINDS`].
    pub kind: String,
    /// Executable; defaults to the adapter's usual command name.
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default = "default_agent_timeout")]
    pub timeout_secs: u64,
    /// Use an API key from this environment variable instead of the CLI's own login.
    #[serde(default)]
    pub api_key_env: Option<String>,
    /// Lets the agent run commands to look things up and to carry out approved plans; see
    /// [`Agent::permissions`] for the value in force.
    #[serde(default)]
    pub permissions: Option<Permissions>,
    /// Agent that does the job over when this one is out of credits or over its plan's limit. Only for jobs
    /// that change nothing outside their own checkout (`/ask` and `/pr`).
    #[serde(default)]
    pub fallback: Option<String>,
    /// Older way to write `permissions = "full"`; ignored when `permissions` is set.
    #[serde(default)]
    pub full_access: bool,
}

impl Agent {
    pub fn permissions(&self) -> Permissions {
        let old = if self.full_access { Permissions::Full } else { Permissions::Read };
        self.permissions.unwrap_or(old)
    }
}

/// A folder of the owner where the assistant can list, read and create files, and an agent can
/// work with `/do`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Folder {
    pub id: String,
    /// Relative paths start at the config file's folder.
    pub path: PathBuf,
    /// Agent for `/do`; default: the agent of the first project that is not in WSL.
    #[serde(default)]
    pub agent: Option<String>,
}

/// A contact or group the owner trusts: the pilot routes each request in it to one of
/// `projects` and queues an agent answer, saved as a draft (never sent by itself).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trusted {
    pub jid: String,
    #[serde(default)]
    pub name: Option<String>,
    /// Projects its requests can be about.
    pub projects: Vec<String>,
    /// Queue an agent answer for each request (default true); off: routing and summaries only.
    #[serde(default = "default_true")]
    pub auto_answer: bool,
    /// Tell the owner in their own chat when an answer is ready (default true).
    #[serde(default = "default_true")]
    pub notify: bool,
    /// Keep agent results in Jobs as read-only investigations and describe incoming images locally.
    #[serde(default)]
    pub investigate: bool,
}

/// Agent jobs (`/ask`, `/pr`, `/do`): where their throwaway git worktrees live and how many run at once.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobsSection {
    /// Folder for job worktrees. Must be outside every project's working copy. Default: a
    /// `whatsrust-pilot-jobs` folder in the system temp directory.
    #[serde(default)]
    pub worktree_dir: Option<PathBuf>,
    /// Jobs running at the same time; the rest wait in the queue.
    #[serde(default = "default_max_concurrent")]
    pub max_concurrent: usize,
    /// Time limit of a read-only `/ask` job (also capped by the agent's `timeout_secs`).
    #[serde(default = "default_ask_timeout")]
    pub ask_timeout_secs: u64,
    /// Time limit of a `/pr` or `/do` job, agent run and tests together (also capped by the
    /// agent's `timeout_secs`).
    #[serde(default = "default_fix_timeout")]
    pub fix_timeout_secs: u64,
    /// Linux folder for the job worktrees of `wsl` projects (inside each distro).
    #[serde(default = "default_wsl_worktree_dir")]
    pub wsl_worktree_dir: String,
}

impl Default for JobsSection {
    fn default() -> Self {
        Self {
            worktree_dir: None,
            max_concurrent: default_max_concurrent(),
            ask_timeout_secs: default_ask_timeout(),
            fix_timeout_secs: default_fix_timeout(),
            wsl_worktree_dir: default_wsl_worktree_dir(),
        }
    }
}

/// The morning summary in the owner's own chat.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MorningSection {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Local time of this computer, `HH:MM`.
    #[serde(default = "default_morning_time")]
    pub time: String,
    /// Also on Saturday and Sunday.
    #[serde(default = "default_true")]
    pub weekends: bool,
}

impl Default for MorningSection {
    fn default() -> Self {
        Self { enabled: true, time: default_morning_time(), weekends: true }
    }
}

impl MorningSection {
    /// `time` as minutes after midnight; `None` when it is not `HH:MM`.
    pub fn minutes(&self) -> Option<i64> {
        let (h, m) = self.time.split_once(':')?;
        let part = |s: &str, max: i64| {
            let ok = s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit());
            s.parse::<i64>().ok().filter(|n| ok && *n < max)
        };
        Some(part(h, 24)? * 60 + part(m, 60)?)
    }
}

fn default_morning_time() -> String {
    "08:00".into()
}

/// Client requests and the files that can go with a draft.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestsSection {
    /// Let triage find requests in the conversations and close the delivered ones.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// The only folder a draft can take a file from (relative to the config file's folder).
    #[serde(default = "default_files_dir")]
    pub files_dir: PathBuf,
}

impl Default for RequestsSection {
    fn default() -> Self {
        Self { enabled: true, files_dir: default_files_dir() }
    }
}

fn default_files_dir() -> PathBuf {
    "entregas".into()
}

/// Talking to the pilot in the owner's own chat, and approving drafts there.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssistantSection {
    /// Answer plain messages in the owner's own chat, and take "ok"/"no" for drafts there.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Also show drafts the pilot wrote by itself (automation 2 and 3) in that chat.
    #[serde(default = "default_true")]
    pub offer_drafts: bool,
}

impl Default for AssistantSection {
    fn default() -> Self {
        Self { enabled: true, offer_drafts: true }
    }
}

fn default_wsl_worktree_dir() -> String {
    "/tmp/whatsrust-pilot-jobs".into()
}

impl JobsSection {
    pub fn worktree_dir(&self) -> PathBuf {
        self.worktree_dir.clone().unwrap_or_else(|| std::env::temp_dir().join("whatsrust-pilot-jobs"))
    }
}

fn default_max_concurrent() -> usize {
    2
}
fn default_ask_timeout() -> u64 {
    600
}
fn default_fix_timeout() -> u64 {
    1800
}

fn default_whatsrust_url() -> String {
    "http://127.0.0.1:7270".into()
}
fn default_whatsrust_token_env() -> String {
    "WHATSRUST_API_TOKEN".into()
}
fn default_db() -> PathBuf {
    PathBuf::from("pilot.db")
}
fn default_bind() -> String {
    "127.0.0.1:7280".into()
}
fn default_backfill_days() -> u32 {
    7
}
fn default_true() -> bool {
    true
}
fn default_debounce_secs() -> u64 {
    20
}
fn default_confidence_threshold() -> f64 {
    0.7
}
fn default_max_age_hours() -> u64 {
    48
}
fn default_context_messages() -> usize {
    60
}
fn default_full_resummary_every() -> i64 {
    50
}
fn default_max_daily_tokens() -> u64 {
    2_000_000
}
fn default_llm_timeout() -> u64 {
    120
}
fn default_resync_secs() -> u64 {
    300
}
fn default_stream_idle_secs() -> u64 {
    90
}
fn default_llm_base_url() -> String {
    "https://generativelanguage.googleapis.com/v1beta/openai".into()
}
fn default_llm_api_key_env() -> String {
    "GEMINI_API_KEY".into()
}
fn default_llm_model() -> String {
    "gemini-3.5-flash".into()
}
fn default_max_daily_usd() -> f64 {
    2.0
}
fn default_automation() -> u8 {
    1
}
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}
/// How one of a project's `repos` is written in `pr.bases` and in messages.
pub fn repo_name(repo: &Path) -> String {
    repo.to_string_lossy().replace('\\', "/")
}

fn valid_branch(b: &str) -> bool {
    !b.is_empty()
        && !b.starts_with(['-', '/'])
        && !b.contains("..")
        && b.chars().all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c))
}

fn default_base_branch() -> String {
    "main".into()
}
fn default_agent_timeout() -> u64 {
    1800
}

impl Config {
    /// Read, parse and validate a config file. Relative paths are resolved against its folder.
    pub fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path).with_context(|| format!("cannot read config {}", path.display()))?;
        let mut cfg = Self::parse(&raw).with_context(|| format!("invalid config {}", path.display()))?;
        let base = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
        // Absolute: git runs with `-C <project>`, so a relative worktree path would land
        // inside the project instead of next to this file.
        let base = &std::path::absolute(base).with_context(|| format!("resolving {}", base.display()))?;
        if cfg.pilot.db.is_relative() {
            cfg.pilot.db = base.join(&cfg.pilot.db);
        }
        if cfg.requests.files_dir.is_relative() {
            cfg.requests.files_dir = base.join(&cfg.requests.files_dir);
        }
        for f in cfg.folders.iter_mut().filter(|f| f.path.is_relative()) {
            f.path = base.join(&f.path);
        }
        if let Some(dir) = cfg.jobs.worktree_dir.as_mut().filter(|d| d.is_relative()) {
            *dir = base.join(&*dir);
        }
        cfg.base_dir = base.to_path_buf();
        cfg.validate_paths()?;
        Ok(cfg)
    }

    /// Parse and run the checks that don't touch the filesystem.
    pub fn parse(raw: &str) -> Result<Self> {
        let mut cfg: Config = toml::from_str(raw)?;
        // The old name of /pr.
        for command in cfg.senders.iter_mut().flat_map(|s| s.allow.iter_mut()).filter(|c| *c == "fix") {
            *command = "pr".into();
        }
        cfg.validate()?;
        Ok(cfg)
    }

    fn validate(&self) -> Result<()> {
        let mut errors = Vec::new();

        if self.morning.minutes().is_none() {
            errors.push(format!("morning.time must be a time like 08:00 (got {:?})", self.morning.time));
        }
        if !(1..=8).contains(&self.jobs.max_concurrent) {
            errors.push(format!("jobs.max_concurrent must be 1-8 (got {})", self.jobs.max_concurrent));
        }
        if !(30..=7200).contains(&self.jobs.ask_timeout_secs) {
            errors.push(format!("jobs.ask_timeout_secs must be 30-7200 (got {})", self.jobs.ask_timeout_secs));
        }
        if !(60..=14400).contains(&self.jobs.fix_timeout_secs) {
            errors.push(format!("jobs.fix_timeout_secs must be 60-14400 (got {})", self.jobs.fix_timeout_secs));
        }

        if !self.pilot.whatsrust_url.starts_with("http://") {
            errors.push(format!("pilot.whatsrust_url must start with http:// (got {:?})", self.pilot.whatsrust_url));
        }
        match self.pilot.bind.parse::<SocketAddr>() {
            Ok(addr) if !addr.ip().is_loopback() && self.pilot.ui_token_env.is_none() => {
                errors.push("pilot.ui_token_env is required when pilot.bind is not a loopback address".into())
            }
            Ok(_) => {}
            Err(_) => errors.push(format!("pilot.bind is not an ip:port address ({:?})", self.pilot.bind)),
        }
        if self.pilot.owner_jids.is_empty() {
            errors.push("pilot.owner_jids must list at least your own JID".into());
        }
        for jid in &self.pilot.owner_jids {
            if !jid.contains('@') {
                errors.push(format!("pilot.owner_jids: {jid:?} is not a full JID (missing @)"));
            }
        }
        if !self.llm.max_daily_usd.is_finite() || self.llm.max_daily_usd < 0.0 {
            errors.push("llm.max_daily_usd must be zero or positive".into());
        }
        for (name, price) in [
            ("llm.price_in_per_mtok", self.llm.price_in_per_mtok),
            ("llm.price_out_per_mtok", self.llm.price_out_per_mtok),
        ] {
            if price.is_some_and(|p| !p.is_finite() || p < 0.0) {
                errors.push(format!("{name} must be zero or positive"));
            }
        }
        if self.llm.price_in_per_mtok.is_some() != self.llm.price_out_per_mtok.is_some() {
            errors.push("llm.price_in_per_mtok and llm.price_out_per_mtok must be set together".into());
        }
        if !self.llm.base_url.starts_with("https://") && !self.llm.base_url.starts_with("http://") {
            errors.push(format!("llm.base_url must be an http(s) URL (got {:?})", self.llm.base_url));
        }
        if self.llm.model.trim().is_empty() {
            errors.push("llm.model must not be empty".into());
        }
        if self.llm.timeout_secs == 0 {
            errors.push("llm.timeout_secs must be at least 1".into());
        }
        // Checked even when it is off: local-only chats must never leave this computer.
        if !is_loopback_url(&self.local.base_url) {
            errors.push(format!(
                "local.base_url must be on this computer, like http://127.0.0.1:1234/v1 (got {:?})",
                self.local.base_url
            ));
        }
        if self.local.model.trim().is_empty() {
            errors.push("local.model must not be empty".into());
        }
        if self.local.timeout_secs == 0 {
            errors.push("local.timeout_secs must be at least 1".into());
        }
        if !(1..=32).contains(&self.local.video_frames) {
            errors.push("local.video_frames must be between 1 and 32".into());
        }
        let t = &self.triage;
        if !(0.0..=1.0).contains(&t.confidence_threshold) {
            errors.push("triage.confidence_threshold must be between 0 and 1".into());
        }
        if !(5..=500).contains(&t.context_messages) {
            errors.push("triage.context_messages must be between 5 and 500".into());
        }
        if t.full_resummary_every < 1 {
            errors.push("triage.full_resummary_every must be at least 1".into());
        }

        for s in &self.senders {
            if !s.jid.contains('@') {
                errors.push(format!("senders: {:?} is not a full JID (missing @)", s.jid));
            }
            for cmd in &s.allow {
                if !COMMANDS.contains(&cmd.as_str()) {
                    errors.push(format!(
                        "senders {:?}: unknown command {cmd:?} (known: {})",
                        s.jid,
                        COMMANDS.join(", ")
                    ));
                }
            }
        }

        let mut agent_ids = HashSet::new();
        for a in &self.agents {
            if !agent_ids.insert(a.id.as_str()) {
                errors.push(format!("agents: duplicate id {:?}", a.id));
            }
            if !AGENT_KINDS.contains(&a.kind.as_str()) {
                errors.push(format!(
                    "agents {:?}: unknown kind {:?} (known: {})",
                    a.id,
                    a.kind,
                    AGENT_KINDS.join(", ")
                ));
            }
            if a.kind == "generic" && a.command.is_none() {
                errors.push(format!("agents {:?}: kind \"generic\" needs a command", a.id));
            }
            if a.kind == "generic" && a.permissions == Some(Permissions::Auto) {
                errors.push(format!("agents {:?}: kind \"generic\" has no auto mode", a.id));
            }
        }

        for a in &self.agents {
            if let Some(f) = a.fallback.as_deref().filter(|f| *f == a.id || !agent_ids.contains(f)) {
                errors.push(format!("agents {:?}: fallback {f:?} must be another agent in [[agents]]", a.id));
            }
        }

        let mut folder_ids = HashSet::new();
        for f in &self.folders {
            if !valid_id(&f.id) {
                errors.push(format!("folders: id {:?} must be non-empty and use only a-z, 0-9, - or _", f.id));
            }
            if !folder_ids.insert(f.id.to_ascii_lowercase()) {
                errors.push(format!("folders: duplicate id {:?}", f.id));
            }
            if let Some(agent) = f.agent.as_deref().filter(|a| !agent_ids.contains(a)) {
                errors.push(format!("folders {:?}: agent {agent:?} is not defined in [[agents]]", f.id));
            }
        }

        let mut project_ids = HashSet::new();
        for p in &self.projects {
            if !valid_id(&p.id) {
                errors.push(format!("projects: id {:?} must be non-empty and use only a-z, 0-9, - or _", p.id));
            }
            if !project_ids.insert(p.id.as_str()) {
                errors.push(format!("projects: duplicate id {:?}", p.id));
            }
            if p.automation > 3 {
                errors.push(format!("projects {:?}: automation must be 0-3", p.id));
            }
            if let Some(agent) = &p.agent {
                if !agent_ids.contains(agent.as_str()) {
                    errors.push(format!("projects {:?}: agent {agent:?} is not defined in [[agents]]", p.id));
                }
            }
            if p.automation >= 3 && p.agent.is_none() {
                errors.push(format!("projects {:?}: automation 3 needs an agent", p.id));
            }
            if p.pr.enabled && p.agent.is_none() {
                errors.push(format!("projects {:?}: pr.enabled needs an agent", p.id));
            }
            if !valid_branch(&p.pr.base) {
                errors.push(format!("projects {:?}: pr.base {:?} is not a valid branch name", p.id, p.pr.base));
            }
            for (repo, base) in &p.pr.bases {
                if !p.repos.iter().any(|r| repo_name(r) == *repo) {
                    errors.push(format!("projects {:?}: pr.bases: {repo:?} is not one of its repos", p.id));
                }
                if !valid_branch(base) {
                    errors.push(format!("projects {:?}: pr.bases: {base:?} is not a valid branch name", p.id));
                }
            }
            if p.pr.test_command.as_deref().is_some_and(|c| c.trim().is_empty()) {
                errors.push(format!("projects {:?}: pr.test_command is empty", p.id));
            }
            for jid in &p.chats {
                if !jid.contains('@') {
                    errors.push(format!("projects {:?}: chat {jid:?} is not a full JID (missing @)", p.id));
                }
            }
            for r in &p.repos {
                if r.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
                    errors.push(format!(
                        "projects {:?}: repo {} must be a relative path inside workdir",
                        p.id,
                        r.display()
                    ));
                }
            }
            for l in &p.link {
                if l.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
                    errors.push(format!(
                        "projects {:?}: link {} must be a relative path inside workdir",
                        p.id,
                        l.display()
                    ));
                }
            }
            if !p.link.is_empty() && !p.wsl {
                errors.push(format!("projects {:?}: link is only supported with wsl = true", p.id));
            }
            if p.wsl && crate::wsl::split_unc(&p.workdir).is_none() {
                errors.push(format!(
                    "projects {:?}: wsl = true needs a workdir like \\\\wsl.localhost\\<distro>\\home\\... (got {})",
                    p.id,
                    p.workdir.display()
                ));
            }
        }
        let wdir = &self.jobs.wsl_worktree_dir;
        if !wdir.starts_with('/') || wdir.split('/').any(|c| c == "..") || wdir.trim_end_matches('/').is_empty() {
            errors.push(format!("jobs.wsl_worktree_dir must be an absolute Linux folder (got {wdir:?})"));
        }

        let mut trusted = HashSet::new();
        for t in &self.trusted {
            if !t.jid.contains('@') {
                errors.push(format!("trusted: {:?} is not a full JID (missing @)", t.jid));
            }
            if !trusted.insert(bare_jid(&t.jid)) {
                errors.push(format!("trusted: duplicate chat {:?}", t.jid));
            }
            if t.projects.is_empty() {
                errors.push(format!("trusted {:?}: list at least one project", t.jid));
            }
            for id in &t.projects {
                match self.project(id) {
                    None => errors.push(format!("trusted {:?}: unknown project {id:?}", t.jid)),
                    Some(p) if t.auto_answer && p.agent.is_none() => {
                        errors.push(format!("trusted {:?}: project {id:?} has no agent (auto_answer needs one)", t.jid))
                    }
                    _ => {}
                }
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            bail!("{}", errors.join("\n"))
        }
    }

    fn validate_paths(&self) -> Result<()> {
        let mut errors = Vec::new();
        for f in &self.folders {
            if !f.path.is_dir() {
                errors.push(format!("folders {:?}: {} does not exist", f.id, f.path.display()));
            } else if crate::folders::holds_pilot(self, &f.path) {
                errors.push(format!(
                    "folders {:?}: {} holds the pilot's own files (pilot.toml or pilot.db); pick a folder inside it",
                    f.id,
                    f.path.display()
                ));
            }
        }
        for p in &self.projects {
            if !p.workdir.is_dir() {
                errors.push(format!("projects {:?}: workdir {} does not exist", p.id, p.workdir.display()));
                continue;
            }
            for r in &p.repos {
                if !p.workdir.join(r).join(".git").exists() {
                    errors.push(format!(
                        "projects {:?}: repo {} is not a git repository",
                        p.id,
                        p.workdir.join(r).display()
                    ));
                }
            }
            if p.agent.is_some() && p.repos.is_empty() && !p.workdir.join(".git").exists() {
                errors.push(format!(
                    "projects {:?}: agent jobs run in git worktrees, but {} is not a git repository",
                    p.id,
                    p.workdir.display()
                ));
            }
            let jobs = self.jobs.worktree_dir();
            let inside = !p.wsl && jobs.starts_with(&p.workdir)
                || matches!((jobs.canonicalize(), p.workdir.canonicalize()), (Ok(j), Ok(w)) if j.starts_with(&w));
            if inside {
                errors.push(format!(
                    "jobs.worktree_dir {} is inside project {:?}; put it outside every working copy",
                    jobs.display(),
                    p.id
                ));
            }
            if p.pr.enabled && p.repos.is_empty() && !p.workdir.join(".git").exists() {
                errors.push(format!(
                    "projects {:?}: pr.enabled but {} is not a git repository",
                    p.id,
                    p.workdir.display()
                ));
            }
            if let Some(brief) = &p.brief {
                if !p.workdir.join(brief).is_file() {
                    errors.push(format!("projects {:?}: brief {} not found in workdir", p.id, brief.display()));
                }
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            bail!("{}", errors.join("\n"))
        }
    }

    /// The daemon API token, if its environment variable is set.
    pub fn whatsrust_token(&self) -> Option<String> {
        std::env::var(&self.pilot.whatsrust_token_env).ok().filter(|t| !t.is_empty())
    }

    pub fn is_owner(&self, jid: &str) -> bool {
        self.pilot.owner_jids.iter().any(|o| same_user(o, jid))
    }

    /// The owner's chat with themself (their phone JID), where command replies go.
    pub fn self_chat(&self) -> String {
        let jids = &self.pilot.owner_jids;
        let jid = jids.iter().find(|j| j.ends_with("@s.whatsapp.net")).or(jids.first());
        jid.map(|j| bare_jid(j)).unwrap_or_default()
    }

    /// May `sender` run `command`? The owner may run every command; others need a
    /// `[[senders]]` entry that allows it.
    pub fn sender_allows(&self, sender: &str, command: &str) -> bool {
        self.is_owner(sender)
            || self.senders.iter().any(|s| same_user(&s.jid, sender) && s.allow.iter().any(|a| a == command))
    }

    /// The LLM API key: the environment variable named by `llm.api_key_env`, else the same
    /// key in a `.env` file next to the config, else in the working directory.
    pub fn llm_api_key(&self) -> Option<String> {
        self.env_value(&self.llm.api_key_env)
    }

    /// The web UI token (`pilot.ui_token_env`), from the environment or `.env`.
    pub fn ui_token(&self) -> Option<String> {
        self.env_value(self.pilot.ui_token_env.as_deref()?)
    }

    /// A variable from the environment, else from `.env` next to the config or in the cwd.
    pub fn env_value(&self, name: &str) -> Option<String> {
        if let Some(v) = std::env::var(name).ok().filter(|v| !v.is_empty()) {
            return Some(v);
        }
        [self.base_dir.join(".env"), PathBuf::from(".env")]
            .iter()
            .filter_map(|p| std::fs::read_to_string(p).ok())
            .find_map(|raw| dotenv_lookup(&raw, name))
    }

    pub fn project(&self, id: &str) -> Option<&Project> {
        self.projects.iter().find(|p| p.id == id)
    }

    /// The folders the pilot may work in: `[[folders]]` and the one with files to send.
    pub fn open_folders(&self) -> Vec<Folder> {
        let mut out = self.folders.clone();
        let files = &self.requests.files_dir;
        let name = files.file_name().and_then(|n| n.to_str()).filter(|n| valid_id(n)).unwrap_or("files");
        let taken = out.iter().any(|f| f.id.eq_ignore_ascii_case(name) || f.path == *files);
        if !taken && !crate::folders::holds_pilot(self, files) {
            out.push(Folder { id: name.to_string(), path: files.clone(), agent: None });
        }
        out
    }

    /// The agent `/do` uses in `folder`.
    pub fn folder_agent(&self, folder: &Folder) -> Option<String> {
        let of_project = || self.projects.iter().filter(|p| !p.wsl).find_map(|p| p.agent.clone());
        folder.agent.clone().or_else(of_project).or_else(|| self.agents.first().map(|a| a.id.clone()))
    }

    /// Where replaced and deleted files are kept.
    pub fn trash_dir(&self) -> PathBuf {
        self.base_dir.join("trash")
    }

    /// The project that lists this chat in `chats`, if any.
    pub fn project_for_chat(&self, chat_jid: &str) -> Option<&Project> {
        self.projects.iter().find(|p| p.chats.iter().any(|c| same_user(c, chat_jid)))
    }

    /// The `[[trusted]]` entry of this chat, if any.
    pub fn trusted(&self, chat_jid: &str) -> Option<&Trusted> {
        self.trusted.iter().find(|t| same_user(&t.jid, chat_jid))
    }

    /// May a job use an agent's `permissions` beyond reading? Only when the owner asked (UI or their own
    /// WhatsApp) or the pilot queued it for a trusted chat; never for a contact's command.
    pub fn full_access_allowed(&self, requested_by: &str, chat_jid: Option<&str>) -> bool {
        match requested_by {
            "ui" => true,
            // `request`: the owner started it, but the text comes from the contact's messages.
            "auto" | "request" => chat_jid.is_some_and(|c| self.trusted(c).is_some()),
            other => other.strip_prefix("whatsapp:").is_some_and(|j| self.is_owner(j)),
        }
    }

    /// The first project mapped to one of these WhatsApp label names (case-insensitive).
    pub fn project_for_labels<'a>(&self, labels: impl IntoIterator<Item = &'a str>) -> Option<&Project> {
        let labels: Vec<String> = labels.into_iter().map(|l| l.trim().to_lowercase()).collect();
        self.projects.iter().find(|p| p.labels.iter().any(|l| labels.contains(&l.trim().to_lowercase())))
    }
}

/// Find `KEY=value` in `.env` text. Supports `export KEY=...`, comments and quoted values.
pub fn dotenv_lookup(raw: &str, key: &str) -> Option<String> {
    raw.lines().find_map(|line| {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let (k, v) = line.split_once('=')?;
        if k.trim() != key || line.starts_with('#') {
            return None;
        }
        let v = v.trim();
        let v = v
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| v.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .unwrap_or(v);
        Some(v.to_string()).filter(|v| !v.is_empty())
    })
}

/// The current config, reloaded from disk when the file changes.
///
/// Checks the file's modification time at most every two seconds. An invalid edit is logged
/// and ignored: the last good config stays in use.
#[derive(Clone)]
pub struct ConfigHandle {
    inner: Arc<Mutex<HandleState>>,
}

struct HandleState {
    path: Option<PathBuf>,
    config: Arc<Config>,
    /// Why the file on disk was rejected, while it stays invalid.
    last_error: Option<String>,
    mtime: Option<SystemTime>,
    checked: Instant,
}

impl ConfigHandle {
    pub fn load(path: &Path) -> Result<Self> {
        let config = Config::load(path)?;
        Ok(Self::with_state(Some(path.to_path_buf()), config))
    }

    /// A handle that never reloads (tests, one-shot commands).
    pub fn fixed(config: Config) -> Self {
        Self::with_state(None, config)
    }

    fn with_state(path: Option<PathBuf>, config: Config) -> Self {
        let mtime = path.as_deref().and_then(mtime_of);
        Self {
            inner: Arc::new(Mutex::new(HandleState {
                path,
                config: Arc::new(config),
                mtime,
                last_error: None,
                checked: Instant::now(),
            })),
        }
    }

    pub fn current(&self) -> Arc<Config> {
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if st.checked.elapsed() >= Duration::from_secs(2) {
            st.checked = Instant::now();
            if let Some(path) = st.path.clone() {
                let mtime = mtime_of(&path);
                if mtime.is_some() && mtime != st.mtime {
                    st.mtime = mtime;
                    match Config::load(&path) {
                        Ok(cfg) => {
                            tracing::info!(path = %path.display(), "config reloaded");
                            st.config = Arc::new(cfg);
                            st.last_error = None;
                        }
                        Err(e) => {
                            tracing::warn!(
                                error = %format!("{e:#}"),
                                "config change ignored: the file is invalid; keeping the previous config"
                            );
                            st.last_error = Some(format!("{e:#}"));
                        }
                    }
                }
            }
        }
        st.config.clone()
    }
}

impl ConfigHandle {
    /// The config file path, if this handle reloads from one.
    pub fn path(&self) -> Option<PathBuf> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).path.clone()
    }

    /// Change the config file with `edit`, keeping its comments and layout. The result is
    /// validated like a file loaded at startup before it replaces the file; an invalid result
    /// leaves the file untouched and returns the validation error. Takes effect at once.
    pub fn edit_file(&self, edit: impl FnOnce(&mut toml_edit::DocumentMut) -> Result<()>) -> Result<()> {
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let path = st.path.clone().context("this config is not backed by a file")?;
        let raw = std::fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
        let mut doc: toml_edit::DocumentMut = raw.parse().context("the config file is not valid TOML")?;
        edit(&mut doc)?;
        let new = doc.to_string();
        // Next to the real file, so relative paths resolve the same way.
        let tmp =
            path.with_file_name(format!(".{}.edit", path.file_name().and_then(|n| n.to_str()).unwrap_or("pilot.toml")));
        std::fs::write(&tmp, &new).with_context(|| format!("cannot write {}", tmp.display()))?;
        let cfg = match Config::load(&tmp) {
            Ok(c) => c,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                // Name the real file, not the temporary copy.
                let msg = format!("{e:#}").replace(&tmp.display().to_string(), &path.display().to_string());
                bail!("not saved: {msg}");
            }
        };
        std::fs::rename(&tmp, &path).with_context(|| format!("cannot replace {}", path.display()))?;
        tracing::info!(path = %path.display(), "config saved from the web UI");
        st.config = Arc::new(cfg);
        st.mtime = mtime_of(&path);
        st.last_error = None;
        Ok(())
    }

    /// The validation error of the file on disk, when an edit was rejected.
    pub fn last_error(&self) -> Option<String> {
        self.current();
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).last_error.clone()
    }
}

fn mtime_of(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Normalize a JID as the daemon reports it. Some history rows carry a bare phone number
/// (`557100000000`); those become `557100000000@s.whatsapp.net`.
pub fn normalize_jid(j: &str) -> String {
    let j = j.trim();
    if !j.contains('@') && !j.is_empty() && j.chars().all(|c| c.is_ascii_digit()) {
        format!("{j}@s.whatsapp.net")
    } else {
        j.to_string()
    }
}

/// [`normalize_jid`] plus dropping a device suffix: `123:7@lid` becomes `123@lid`.
pub fn bare_jid(j: &str) -> String {
    let j = normalize_jid(j);
    match j.split_once('@') {
        Some((user, server)) => format!("{}@{server}", user.split(':').next().unwrap_or(user)),
        None => j,
    }
}

/// Compare two JIDs by user part and server, ignoring a device suffix (`user:device@server`).
pub fn same_user(a: &str, b: &str) -> bool {
    fn split(j: &str) -> (String, String) {
        let j = normalize_jid(j);
        let (user, server) = j.split_once('@').unwrap_or((&j, ""));
        let user = user.split(':').next().unwrap_or(user);
        (user.to_string(), server.to_string())
    }
    split(a) == split(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = r#"
[pilot]
owner_jids = ["5577991229001@s.whatsapp.net"]
"#;

    #[test]
    fn minimal_config_gets_defaults() {
        let cfg = Config::parse(MINIMAL).unwrap();
        assert_eq!(cfg.pilot.whatsrust_url, "http://127.0.0.1:7270");
        assert_eq!(cfg.ingest.backfill_days, 7);
        assert_eq!(cfg.llm.model, "gemini-3.5-flash");
        assert!(cfg.projects.is_empty());
    }

    #[test]
    fn rejects_unknown_fields_and_bad_references() {
        assert!(Config::parse("[pilot]\nowner_jids=[\"1@s.whatsapp.net\"]\nfoo=1").is_err());

        let bad = format!(
            "{MINIMAL}
[[projects]]
id = \"x\"
name = \"X\"
workdir = \".\"
agent = \"missing\"
automation = 3

[[senders]]
jid = \"123\"
allow = [\"launch\"]
"
        );
        let err = Config::parse(&bad).unwrap_err().to_string();
        assert!(err.contains("agent \"missing\" is not defined"), "{err}");
        assert!(err.contains("not a full JID"), "{err}");
        assert!(err.contains("unknown command \"launch\""), "{err}");
    }

    #[test]
    fn non_loopback_bind_needs_token() {
        let raw = "[pilot]\nowner_jids=[\"1@s.whatsapp.net\"]\nbind=\"0.0.0.0:7280\"";
        let err = Config::parse(raw).unwrap_err().to_string();
        assert!(err.contains("ui_token_env is required"), "{err}");
    }

    #[test]
    fn owner_match_ignores_device_suffix() {
        let cfg = Config::parse(MINIMAL).unwrap();
        assert!(cfg.is_owner("5577991229001:12@s.whatsapp.net"));
        assert!(cfg.is_owner("5577991229001"), "bare digits from history rows");
        assert!(!cfg.is_owner("5577991229001@lid"));
        assert!(!cfg.is_owner("5511000000000@s.whatsapp.net"));
        assert_eq!(bare_jid("123:7@lid"), "123@lid");
        assert_eq!(bare_jid("55119"), "55119@s.whatsapp.net");
    }

    #[test]
    fn triage_and_llm_settings_are_checked() {
        let cfg = Config::parse(MINIMAL).unwrap();
        assert_eq!(cfg.triage.debounce_secs, 20);
        assert_eq!(cfg.llm.cost_usd(1_000_000, 0), None, "no prices, no cost");

        let raw = format!(
            "{MINIMAL}\n[triage]\nconfidence_threshold = 1.5\ncontext_messages = 2\n\
             [llm]\nbase_url = \"ftp://x\"\nprice_in_per_mtok = 0.3\n"
        );
        let err = Config::parse(&raw).unwrap_err().to_string();
        assert!(err.contains("confidence_threshold"), "{err}");
        assert!(err.contains("context_messages"), "{err}");
        assert!(err.contains("base_url"), "{err}");
        assert!(err.contains("must be set together"), "{err}");

        let priced = format!("{MINIMAL}\n[llm]\nprice_in_per_mtok = 0.5\nprice_out_per_mtok = 2.0\n");
        let cfg = Config::parse(&priced).unwrap();
        assert_eq!(cfg.llm.cost_usd(2_000_000, 500_000), Some(2.0));
    }

    #[test]
    fn the_local_model_must_be_on_this_computer() {
        let with = |url: &str| {
            Config::parse(&format!(
                "[pilot]\nowner_jids = [\"1@s.whatsapp.net\"]\n[local]\nenabled = true\nbase_url = \"{url}\"\n"
            ))
        };
        for ok in ["http://127.0.0.1:1234/v1", "http://localhost:8888/v1", "http://[::1]:80/v1", "http://127.0.0.1/v1"]
        {
            assert!(with(ok).is_ok(), "{ok}");
        }
        for bad in [
            "https://api.openai.com/v1",
            "http://192.168.0.9:1234/v1",
            "http://localhost.evil.com/v1",
            "http://127.0.0.1:1234@evil.com/v1",
            "http://localhost@evil.com",
        ] {
            assert!(with(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_config_loaded_by_bare_file_name_gets_absolute_paths() {
        // Tests run in the crate folder, which holds the example config.
        let dir = std::env::temp_dir().join(format!("pilot-relcfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("pilot.toml");
        std::fs::write(&file, format!("{MINIMAL}\n[jobs]\nworktree_dir = \"jobs\"\n")).unwrap();
        let rel = Path::new("pilot.example.toml");
        let cfg = Config::load(rel).unwrap();
        assert!(cfg.pilot.db.is_absolute(), "{}", cfg.pilot.db.display());
        assert!(cfg.base_dir.is_absolute());
        let cfg = Config::load(&file).unwrap();
        assert_eq!(cfg.jobs.worktree_dir(), dir.join("jobs"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dotenv_values() {
        let raw = "# comment\nOTHER=1\nexport GEMINI_API_KEY=\"abc\"\nEMPTY=\n";
        assert_eq!(dotenv_lookup(raw, "GEMINI_API_KEY").as_deref(), Some("abc"));
        assert_eq!(dotenv_lookup(raw, "OTHER").as_deref(), Some("1"));
        assert_eq!(dotenv_lookup(raw, "EMPTY"), None);
        assert_eq!(dotenv_lookup("#KEY=x", "KEY"), None);
    }

    #[test]
    fn project_lookup_by_chat_and_label() {
        let raw = format!(
            "{MINIMAL}
[[projects]]
id = \"shop\"
name = \"Shop\"
workdir = \".\"
chats = [\"120363@g.us\"]
labels = [\"Loja\"]
"
        );
        let cfg = Config::parse(&raw).unwrap();
        assert_eq!(cfg.project_for_chat("120363@g.us").map(|p| p.id.as_str()), Some("shop"));
        assert!(cfg.project_for_chat("999@g.us").is_none());
        assert_eq!(cfg.project_for_labels(["x", " loja "]).map(|p| p.id.as_str()), Some("shop"));
        assert!(cfg.project_for_labels(["x"]).is_none());
    }

    #[test]
    fn trusted_chats_and_full_access() {
        let base = format!(
            "{MINIMAL}
[[agents]]
id = \"agy\"
kind = \"agy\"
full_access = true

[[projects]]
id = \"lab\"
name = \"Lab\"
workdir = \".\"
repos = [\"backend\", \"frontend\"]
agent = \"agy\"

[[projects]]
id = \"blog\"
name = \"Blog\"
workdir = \".\"
"
        );
        let ok = format!("{base}\n[[trusted]]\njid = \"5571@s.whatsapp.net\"\nprojects = [\"lab\"]\n");
        let cfg = Config::parse(&ok).unwrap();
        let t = cfg.trusted("5571:3@s.whatsapp.net").unwrap();
        assert!(t.auto_answer && t.notify);
        assert_eq!(cfg.agents[0].permissions(), Permissions::Full, "the older setting still works");
        let with = |p: &str| Config::parse(&ok.replace("full_access = true", p)).map(|c| c.agents[0].permissions());
        assert_eq!(with("").unwrap(), Permissions::Read);
        assert_eq!(with("permissions = \"auto\"").unwrap(), Permissions::Auto);
        assert_eq!(with("full_access = true\npermissions = \"auto\"").unwrap(), Permissions::Auto);
        assert!(with("permissions = \"always\"").is_err());
        let generic = "[[agents]]\nid = \"g\"\nkind = \"generic\"\ncommand = \"x\"\npermissions = \"auto\"";
        assert!(Config::parse(&format!("{base}\n{generic}")).unwrap_err().to_string().contains("no auto mode"));
        assert_eq!(cfg.projects[0].repos.len(), 2);

        assert!(cfg.full_access_allowed("ui", None));
        assert!(cfg.full_access_allowed("whatsapp:5577991229001@s.whatsapp.net", Some("1@s.whatsapp.net")));
        assert!(cfg.full_access_allowed("auto", Some("5571@s.whatsapp.net")));
        assert!(!cfg.full_access_allowed("auto", Some("5599@s.whatsapp.net")), "untrusted chat");
        // A contact's own command never gets it, even from a trusted chat.
        assert!(!cfg.full_access_allowed("whatsapp:5571@s.whatsapp.net", Some("5571@s.whatsapp.net")));

        let err = |extra: &str| Config::parse(&format!("{base}\n{extra}")).unwrap_err().to_string();
        assert!(err("[[trusted]]\njid = \"5571@s.whatsapp.net\"\nprojects = [\"nope\"]").contains("unknown project"));
        assert!(err("[[trusted]]\njid = \"5571@s.whatsapp.net\"\nprojects = [\"blog\"]").contains("has no agent"));
        assert!(err("[[trusted]]\njid = \"5571@s.whatsapp.net\"\nprojects = []").contains("at least one"));
        let no_answer =
            format!("{base}\n[[trusted]]\njid = \"5571@s.whatsapp.net\"\nprojects = [\"blog\"]\nauto_answer = false");
        assert!(Config::parse(&no_answer).is_ok());
        let escape = ok.replace("repos = [\"backend\", \"frontend\"]", "repos = [\"../other\"]");
        assert!(Config::parse(&escape).unwrap_err().to_string().contains("relative path inside workdir"));
    }

    #[test]
    fn wsl_projects_need_a_wsl_workdir() {
        let project = |extra: &str| {
            format!("{MINIMAL}\n[[projects]]\nid = \"app\"\nname = \"App\"\nworkdir = '\\\\wsl.localhost\\Ubuntu\\home\\me\\app'\n{extra}\n")
        };
        let cfg = Config::parse(&project("wsl = true\nlink = [\"node_modules\", \".env\"]")).unwrap();
        assert!(cfg.projects[0].wsl);
        assert_eq!(cfg.jobs.wsl_worktree_dir, "/tmp/whatsrust-pilot-jobs");
        let err = |extra: &str| Config::parse(&project(extra)).unwrap_err().to_string();
        assert!(err("link = [\".env\"]").contains("only supported with wsl"));
        assert!(err("wsl = true\nlink = [\"../x\"]").contains("relative path inside workdir"));
        let agent = "[[agents]]\nid = \"a\"\nkind = \"claude\"";
        let pr = project(&format!("wsl = true\nagent = \"a\"\npr = {{ enabled = true }}\n{agent}"));
        assert!(Config::parse(&pr).unwrap().projects[0].pr.enabled);
        let windows =
            format!("{MINIMAL}\n[[projects]]\nid = \"app\"\nname = \"App\"\nworkdir = \"C:/code/app\"\nwsl = true\n");
        assert!(Config::parse(&windows).unwrap_err().to_string().contains("wsl.localhost"));
        let bad_dir = format!("{}\n[jobs]\nwsl_worktree_dir = \"tmp/jobs\"\n", project("wsl = true"));
        assert!(Config::parse(&bad_dir).unwrap_err().to_string().contains("absolute Linux folder"));
    }
}
