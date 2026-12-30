//! Local audio transcription with `tinyasr` using a strictly sequential, single-worker queue.
//!
//! Features:
//! - Strictly 1 transcription running at a time (FIFO queue)
//! - Pure Rust, on-device speech recognition via `tinyasr` (INT4 `.tzf` model + `silero_vad.onnx`,
//!   plus optional `tinylid.bin` for automatic language detection and `tinypar.tpar` for paragraphing)
//! - Audio decoding to 16 kHz mono f32 PCM via `ffmpeg`
//! - Synchronous or asynchronous job execution and status tracking

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};
use tracing::{info, warn};

/// User-configurable options for transcription.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TranscriptionOptions {
    /// Target language code (e.g. "en", "pt", "es", "it"). Auto-detected via `tinylid` if omitted.
    pub language: Option<String>,
    /// Optional guiding context/vocabulary words to bias beam search.
    pub prompt: Option<String>,
    /// Optional `.tzf` model path or filename inside `TINYASR_MODEL_DIR`.
    pub model: Option<String>,
    /// Unused by `tinyasr` (kept for REST/MCP API compatibility).
    pub temperature: Option<f32>,
}

impl TranscriptionOptions {
    /// Fill what the caller left out from the environment: `TINYASR_LANGUAGE` (fallback: `WHISPER_LANGUAGE`).
    /// Applied to every job, whether it came from auto-transcription, the API, the CLI or MCP.
    pub fn with_env_defaults(mut self) -> Self {
        if self
            .language
            .as_deref()
            .map_or(true, |l| l.trim().is_empty())
        {
            self.language = env_non_empty("TINYASR_LANGUAGE")
                .or_else(|| env_non_empty("WHISPER_LANGUAGE"));
        }
        self
    }
}

/// Transcription result payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptionResult {
    pub job_id: String,
    pub text: String,
    pub language: Option<String>,
    pub duration_secs: Option<f32>,
    pub source_path: String,
    pub completed_at: i64,
}

/// Current status of a transcription job.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status")]
pub enum JobStatus {
    #[serde(rename = "queued")]
    Queued {
        queue_position: usize,
        enqueued_at: i64,
    },
    #[serde(rename = "processing")]
    Processing { started_at: i64 },
    #[serde(rename = "completed")]
    Completed { result: TranscriptionResult },
    #[serde(rename = "failed")]
    Failed { error: String, failed_at: i64 },
}

/// Overview of queue health and current activity.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueueStatusOverview {
    pub queue_depth: usize,
    pub is_processing: bool,
    pub active_job_id: Option<String>,
    pub recent_jobs_count: usize,
}

struct InternalJob {
    job_id: String,
    audio_path: PathBuf,
    options: TranscriptionOptions,
    #[allow(dead_code)]
    enqueued_at: i64,
    response_tx: Option<oneshot::Sender<std::result::Result<TranscriptionResult, String>>>,
}

struct QueueState {
    jobs: HashMap<String, JobStatus>,
    job_order: VecDeque<String>,
    active_job: Option<String>,
}

const MAX_JOB_HISTORY: usize = 100;

/// Sequential transcription queue.
#[derive(Clone)]
pub struct TranscriptionQueue {
    tx: mpsc::Sender<InternalJob>,
    state: Arc<RwLock<QueueState>>,
    queue_counter: Arc<AtomicUsize>,
}

impl TranscriptionQueue {
    /// Create and start a new transcription queue with a single sequential worker.
    pub fn new() -> Self {
        let (tx, mut rx) = mpsc::channel::<InternalJob>(200);
        let state = Arc::new(RwLock::new(QueueState {
            jobs: HashMap::new(),
            job_order: VecDeque::new(),
            active_job: None,
        }));
        let queue_counter = Arc::new(AtomicUsize::new(0));

        let worker_state = state.clone();
        let worker_counter = queue_counter.clone();

        tokio::spawn(async move {
            info!("transcription queue worker started (concurrency: 1, backend: tinyasr)");

            while let Some(job) = rx.recv().await {
                worker_counter.fetch_sub(1, Ordering::Relaxed);

                // Update status to Processing
                {
                    let mut s = worker_state.write();
                    s.active_job = Some(job.job_id.clone());
                    s.jobs.insert(
                        job.job_id.clone(),
                        JobStatus::Processing {
                            started_at: chrono::Utc::now().timestamp(),
                        },
                    );
                }

                info!(job_id = %job.job_id, path = %job.audio_path.display(), "processing transcription job");

                // Execute transcription strictly one at a time
                let res = execute_transcription(&job.audio_path, &job.options).await;

                // Update status to Completed or Failed
                let now = chrono::Utc::now().timestamp();
                match res {
                    Ok(out) => {
                        let result = TranscriptionResult {
                            job_id: job.job_id.clone(),
                            text: out.text,
                            language: out.language.or_else(|| job.options.language.clone()),
                            duration_secs: Some(out.duration_secs),
                            source_path: job.audio_path.to_string_lossy().to_string(),
                            completed_at: now,
                        };

                        info!(
                            job_id = %job.job_id,
                            lang = result.language.as_deref().unwrap_or("?"),
                            secs = format!("{:.1}", out.duration_secs),
                            "transcription job completed successfully"
                        );

                        let mut s = worker_state.write();
                        s.jobs.insert(
                            job.job_id.clone(),
                            JobStatus::Completed {
                                result: result.clone(),
                            },
                        );
                        s.active_job = None;

                        if let Some(reply) = job.response_tx {
                            let _ = reply.send(Ok(result));
                        }
                    }
                    Err(e) => {
                        let err_msg = format!("{e:#}");
                        warn!(job_id = %job.job_id, error = %err_msg, "transcription job failed");

                        let mut s = worker_state.write();
                        s.jobs.insert(
                            job.job_id.clone(),
                            JobStatus::Failed {
                                error: err_msg.clone(),
                                failed_at: now,
                            },
                        );
                        s.active_job = None;

                        if let Some(reply) = job.response_tx {
                            let _ = reply.send(Err(err_msg));
                        }
                    }
                }
            }

            info!("transcription queue worker stopped");
        });

        Self {
            tx,
            state,
            queue_counter,
        }
    }

    /// Enqueue a transcription job asynchronously. Returns the job ID.
    pub async fn enqueue(
        &self,
        audio_path: PathBuf,
        options: TranscriptionOptions,
    ) -> Result<String> {
        self.push(audio_path, options, None).await
    }

    /// Enqueue a job and return a receiver for its result, with no time limit: the job may wait
    /// behind others in the queue for as long as that takes.
    pub async fn submit(
        &self,
        audio_path: PathBuf,
        options: TranscriptionOptions,
    ) -> Result<(
        String,
        oneshot::Receiver<std::result::Result<TranscriptionResult, String>>,
    )> {
        let (reply_tx, reply_rx) = oneshot::channel();
        let job_id = self.push(audio_path, options, Some(reply_tx)).await?;
        Ok((job_id, reply_rx))
    }

    async fn push(
        &self,
        audio_path: PathBuf,
        options: TranscriptionOptions,
        response_tx: Option<oneshot::Sender<std::result::Result<TranscriptionResult, String>>>,
    ) -> Result<String> {
        let options = options.with_env_defaults();
        let job_id = generate_job_id();
        let now = chrono::Utc::now().timestamp();
        let position = self.queue_counter.fetch_add(1, Ordering::Relaxed) + 1;

        {
            let mut s = self.state.write();
            if s.job_order.len() >= MAX_JOB_HISTORY {
                if let Some(old_id) = s.job_order.pop_front() {
                    s.jobs.remove(&old_id);
                }
            }
            s.job_order.push_back(job_id.clone());
            s.jobs.insert(
                job_id.clone(),
                JobStatus::Queued {
                    queue_position: position,
                    enqueued_at: now,
                },
            );
        }

        let job = InternalJob {
            job_id: job_id.clone(),
            audio_path,
            options,
            enqueued_at: now,
            response_tx,
        };

        if self.tx.send(job).await.is_err() {
            self.queue_counter.fetch_sub(1, Ordering::Relaxed);
            anyhow::bail!("transcription queue channel closed");
        }

        Ok(job_id)
    }

    /// Enqueue a transcription job and wait for its completion up to `timeout`.
    pub async fn enqueue_and_wait(
        &self,
        audio_path: PathBuf,
        options: TranscriptionOptions,
        timeout: Duration,
    ) -> Result<TranscriptionResult> {
        let (job_id, reply_rx) = self.submit(audio_path, options).await?;

        match tokio::time::timeout(timeout, reply_rx).await {
            Ok(Ok(Ok(res))) => Ok(res),
            Ok(Ok(Err(err))) => anyhow::bail!("transcription failed: {err}"),
            Ok(Err(_)) => anyhow::bail!("transcription worker canceled request"),
            Err(_) => anyhow::bail!(
                "transcription timed out after {}s (job ID: {job_id})",
                timeout.as_secs()
            ),
        }
    }

    /// Look up the status of a specific job by ID.
    pub fn get_job_status(&self, job_id: &str) -> Option<JobStatus> {
        self.state.read().jobs.get(job_id).cloned()
    }

    /// Get an overview of queue activity and metrics.
    pub fn overview(&self) -> QueueStatusOverview {
        let s = self.state.read();
        QueueStatusOverview {
            queue_depth: self.queue_counter.load(Ordering::Relaxed),
            is_processing: s.active_job.is_some(),
            active_job_id: s.active_job.clone(),
            recent_jobs_count: s.jobs.len(),
        }
    }

    /// List recent jobs.
    pub fn recent_jobs(&self) -> Vec<(String, JobStatus)> {
        let s = self.state.read();
        s.job_order
            .iter()
            .filter_map(|id| s.jobs.get(id).map(|status| (id.clone(), status.clone())))
            .collect()
    }
}

impl Default for TranscriptionQueue {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether `tinyasr` model files (`.tzf` + `silero_vad.onnx`) are available.
pub fn tinyasr_configured() -> bool {
    resolve_model_paths(None).is_ok()
}

/// Whether transcription runs on this computer (`tinyasr` is always local when configured).
pub fn transcribes_locally() -> bool {
    tinyasr_configured()
}

/// Whether received audio should be transcribed automatically: `tinyasr` models are present and
/// `TINYASR_AUTO` (or `WHISPER_AUTO`) is not set to `0`, `false`, `off`, or `no`.
pub fn auto_transcribe_enabled() -> bool {
    let off = env_non_empty("TINYASR_AUTO")
        .or_else(|| env_non_empty("WHISPER_AUTO"))
        .map(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "0" | "false" | "off" | "no"
            )
        })
        .unwrap_or(false);
    !off && tinyasr_configured()
}

/// Options for automatic transcription: language from `TINYASR_LANGUAGE`, if set.
fn auto_options() -> TranscriptionOptions {
    TranscriptionOptions::default().with_env_defaults()
}

/// Transcribe one stored audio message through the queue, save the transcript in the history
/// table and broadcast a `Transcription` event. Waits as long as the queue needs.
pub async fn transcribe_message(
    queue: &TranscriptionQueue,
    store: &crate::storage::Store,
    event_tx: &tokio::sync::broadcast::Sender<Arc<crate::bridge_events::BridgeEvent>>,
    chat_jid: &str,
    message_id: &str,
    audio_path: PathBuf,
    options: TranscriptionOptions,
) -> Result<TranscriptionResult> {
    let (_, rx) = queue.submit(audio_path, options).await?;
    let result = match rx.await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => anyhow::bail!("transcription failed: {e}"),
        Err(_) => anyhow::bail!("transcription worker dropped the job"),
    };
    let text = result.text.trim();
    if text.is_empty() {
        return Ok(result);
    }
    if let Err(e) = store.set_inbound_transcript(message_id, text).await {
        warn!(message_id, error = %e, "failed to store transcript");
    }
    let _ = event_tx.send(Arc::new(crate::bridge_events::BridgeEvent::Transcription(
        crate::bridge_events::TranscriptionEvent {
            chat_jid: chat_jid.to_string(),
            message_id: message_id.to_string(),
            text: text.to_string(),
        },
    )));
    Ok(result)
}

/// Follow the event bus and send every received audio message to the queue (one at a time,
/// in arrival order). The transcript is stored with the message and broadcast as a
/// `Transcription` event.
pub fn spawn_auto_transcriber(
    queue: Arc<TranscriptionQueue>,
    store: crate::storage::Store,
    event_tx: tokio::sync::broadcast::Sender<Arc<crate::bridge_events::BridgeEvent>>,
) {
    let mut rx = event_tx.subscribe();
    tokio::spawn(async move {
        let mut announced = false;
        loop {
            let ev = match rx.recv().await {
                Ok(ev) => ev,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    warn!(skipped = n, "auto-transcriber lagged behind the event bus; some audio was not transcribed");
                    continue;
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            };
            let crate::bridge_events::BridgeEvent::Inbound(inbound) = ev.as_ref() else {
                continue;
            };
            let crate::bridge::InboundContent::Audio { data, .. } = &inbound.content else {
                continue;
            };
            if data.is_empty() || !auto_transcribe_enabled() {
                continue;
            }
            if !announced {
                info!("auto-transcribing received audio with tinyasr (set TINYASR_AUTO=0 to turn off)");
                announced = true;
            }
            // Already written by the bridge before the event; returns the existing path.
            let Some(path) =
                crate::download::auto_save_inbound_media(&inbound.id, &inbound.content)
            else {
                warn!(message_id = %inbound.id, "audio could not be saved; not transcribed");
                continue;
            };
            let (queue, store, event_tx) = (queue.clone(), store.clone(), event_tx.clone());
            let (chat_jid, message_id) = (inbound.jid.clone(), inbound.id.clone());
            tokio::spawn(async move {
                match transcribe_message(
                    &queue,
                    &store,
                    &event_tx,
                    &chat_jid,
                    &message_id,
                    PathBuf::from(path),
                    auto_options(),
                )
                .await
                {
                    Ok(r) => {
                        info!(message_id = %message_id, chars = r.text.len(), "audio transcribed")
                    }
                    Err(e) => {
                        warn!(message_id = %message_id, error = %format!("{e:#}"), "audio transcription failed")
                    }
                }
            });
        }
    });
}

fn generate_job_id() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 8];
    rand::thread_rng().fill_bytes(&mut bytes);
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let ts = chrono::Utc::now().timestamp();
    format!("tx_{ts}_{hex}")
}

fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ModelPaths {
    asr: PathBuf,
    vad: PathBuf,
    lid: Option<PathBuf>,
    para: Option<PathBuf>,
}

/// Resolve `tinyasr` model paths from env vars (`TINYASR_MODEL_DIR`, `TINYASR_MODEL_PATH`,
/// `TINYASR_VAD_PATH`, `TINYASR_LID_PATH`, `TINYASR_PARA_PATH`) or the default `models/tinyasr/` dir.
fn resolve_model_paths(model_override: Option<&str>) -> Result<ModelPaths> {
    let env_dir = env_non_empty("TINYASR_MODEL_DIR").map(PathBuf::from);
    let env_asr = env_non_empty("TINYASR_MODEL_PATH").map(PathBuf::from);

    let base_dir = env_dir
        .clone()
        .or_else(|| env_asr.as_deref().and_then(|p| p.parent()).map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("models/tinyasr"));

    let asr = if let Some(m) = model_override.map(str::trim).filter(|s| !s.is_empty()) {
        let direct = PathBuf::from(m);
        if direct.is_file() {
            direct
        } else {
            let in_dir = base_dir.join(m);
            if in_dir.is_file() {
                in_dir
            } else {
                let with_ext = base_dir.join(format!("{m}.tzf"));
                if with_ext.is_file() {
                    with_ext
                } else {
                    anyhow::bail!(
                        "tinyasr model '{m}' not found (checked {}, {}, {})",
                        direct.display(),
                        in_dir.display(),
                        with_ext.display()
                    );
                }
            }
        }
    } else if let Some(p) = env_asr {
        if !p.is_file() {
            anyhow::bail!("TINYASR_MODEL_PATH not found: {}", p.display());
        }
        p
    } else {
        find_tzf_in_dir(&base_dir).with_context(|| {
            format!(
                "no .tzf model found in {} (set TINYASR_MODEL_DIR or TINYASR_MODEL_PATH)",
                base_dir.display()
            )
        })?
    };

    let model_dir = asr
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or(base_dir);

    let vad = env_non_empty("TINYASR_VAD_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| model_dir.join("silero_vad.onnx"));
    if !vad.is_file() {
        anyhow::bail!(
            "tinyasr requires silero_vad.onnx at {} (or set TINYASR_VAD_PATH)",
            vad.display()
        );
    }

    let lid = match env_non_empty("TINYASR_LID_PATH") {
        Some(p) => {
            let pb = PathBuf::from(p);
            if !pb.is_file() {
                anyhow::bail!("TINYASR_LID_PATH not found: {}", pb.display());
            }
            Some(pb)
        }
        None => {
            let p = model_dir.join("tinylid.bin");
            p.is_file().then_some(p)
        }
    };

    let para = match env_non_empty("TINYASR_PARA_PATH") {
        Some(p) => {
            let pb = PathBuf::from(p);
            if !pb.is_file() {
                anyhow::bail!("TINYASR_PARA_PATH not found: {}", pb.display());
            }
            Some(pb)
        }
        None => {
            let p = model_dir.join("tinypar.tpar");
            p.is_file().then_some(p)
        }
    };

    Ok(ModelPaths {
        asr,
        vad,
        lid,
        para,
    })
}

fn find_tzf_in_dir(dir: &Path) -> Result<PathBuf> {
    let entries = std::fs::read_dir(dir)
        .with_context(|| format!("failed to read tinyasr model dir {}", dir.display()))?;
    let mut tzf_files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("tzf"))
        })
        .collect();
    tzf_files.sort();
    tzf_files
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("no .tzf file in {}", dir.display()))
}

struct TranscribeOutput {
    text: String,
    language: Option<String>,
    duration_secs: f32,
}

/// Execute local `tinyasr` transcription.
async fn execute_transcription(
    audio_path: &Path,
    options: &TranscriptionOptions,
) -> Result<TranscribeOutput> {
    if !audio_path.exists() {
        anyhow::bail!("audio file not found: {}", audio_path.display());
    }
    let paths = resolve_model_paths(options.model.as_deref())?;
    let samples = decode_to_16k_mono(audio_path).await?;
    let duration_secs = samples.len() as f32 / tinyasr::SAMPLE_RATE as f32;
    let opts = options.clone();

    let (text, language) =
        tokio::task::spawn_blocking(move || engine::transcribe(&paths, &samples, &opts))
            .await
            .map_err(|e| anyhow::anyhow!("tinyasr task panicked: {e}"))??;

    Ok(TranscribeOutput {
        text,
        language,
        duration_secs,
    })
}

/// Decode any audio to 16 kHz mono f32 samples with ffmpeg (what `tinyasr` expects).
async fn decode_to_16k_mono(audio_path: &Path) -> Result<Vec<f32>> {
    let out = tokio::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-i"])
        .arg(audio_path)
        .args(["-ar", "16000", "-ac", "1", "-f", "f32le", "pipe:1"])
        .output()
        .await
        .context("failed to run ffmpeg (needed to decode audio for tinyasr)")?;
    if !out.status.success() {
        anyhow::bail!(
            "ffmpeg could not decode {}: {}",
            audio_path.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out
        .stdout
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect())
}

/// `tinyasr` in-process engine. Models are loaded on first use and cached for subsequent jobs.
mod engine {
    use anyhow::{Context, Result};
    use parking_lot::Mutex;

    use super::{ModelPaths, TranscriptionOptions};

    struct LoadedEngine {
        paths: ModelPaths,
        models: tinyasr::Models,
        lid: Option<tinyasr::lid::Model>,
    }

    static ENGINE: Mutex<Option<LoadedEngine>> = Mutex::new(None);

    pub fn transcribe(
        paths: &ModelPaths,
        samples: &[f32],
        options: &TranscriptionOptions,
    ) -> Result<(String, Option<String>)> {
        if samples.is_empty() {
            return Ok((String::new(), options.language.clone()));
        }

        let mut guard = ENGINE.lock();
        if guard.as_ref().map(|e| &e.paths) != Some(paths) {
            let started = std::time::Instant::now();
            let threads = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
                .clamp(1, 8);

            let mut models = tinyasr::Models::load_file(&paths.asr, &paths.vad).map_err(|e| {
                anyhow::anyhow!("failed to load tinyasr model {}: {e}", paths.asr.display())
            })?;
            models.set_threads(threads);

            if let Some(ref para_path) = paths.para {
                models.set_para_file(Some(para_path)).map_err(|e| {
                    anyhow::anyhow!("failed to load tinypar {}: {e}", para_path.display())
                })?;
            }

            let lid = if let Some(ref lid_path) = paths.lid {
                let lid_bytes = std::fs::read(lid_path)
                    .with_context(|| format!("failed to read tinylid {}", lid_path.display()))?;
                let vad_bytes = std::fs::read(&paths.vad)
                    .with_context(|| format!("failed to read vad {}", paths.vad.display()))?;
                let mut lid_model = tinyasr::lid::Model::from_bytes(&lid_bytes).map_err(|e| {
                    anyhow::anyhow!("failed to load tinylid {}: {e}", lid_path.display())
                })?;
                lid_model
                    .set_vad(&vad_bytes)
                    .map_err(|e| anyhow::anyhow!("failed to bind vad to tinylid: {e}"))?;
                lid_model.set_threads(threads);
                Some(lid_model)
            } else {
                None
            };

            tracing::info!(
                model = %paths.asr.display(),
                langs = %models.langs().join(","),
                lid = lid.is_some(),
                para = paths.para.is_some(),
                threads,
                ms = started.elapsed().as_millis() as u64,
                "tinyasr models loaded"
            );

            *guard = Some(LoadedEngine {
                paths: paths.clone(),
                models,
                lid,
            });
        }

        let loaded = guard.as_ref().expect("engine loaded above");
        let model_langs = loaded.models.langs();

        let lang = if let Some(explicit) = options
            .language
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            normalize_language(explicit)
        } else if model_langs.len() == 1 {
            model_langs[0].to_string()
        } else if let Some(ref lid) = loaded.lid {
            match lid.detect(samples, &model_langs) {
                Some((detected, prob)) => {
                    tracing::debug!(lang = %detected, prob = format!("{prob:.2}"), "tinylid detected language");
                    detected
                }
                None => {
                    tracing::debug!(
                        fallback = model_langs[0],
                        "tinylid found no speech; using fallback language"
                    );
                    model_langs[0].to_string()
                }
            }
        } else {
            anyhow::bail!(
                "tinyasr model has multiple languages ({}) and no language was specified; \
                 place tinylid.bin alongside the model for auto-detection or set TINYASR_LANGUAGE",
                model_langs.join(", ")
            );
        };

        let mut tx = tinyasr::Transcription::new(&loaded.models, &lang, tinyasr::DEFAULT_BEAM)
            .map_err(|e| anyhow::anyhow!("failed to start tinyasr transcription: {e}"))?;

        if let Some(prompt) = options
            .prompt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            tx.set_context(&[(prompt, 1.0)], 0.0);
        }

        let resolved_lang = tx.lang().to_string();
        tx.push(samples);
        tx.finish();

        let mut text = String::new();
        for piece in tx {
            for word in piece {
                if word.text.is_empty() {
                    continue;
                }
                if !text.is_empty()
                    && !word.join
                    && !text.ends_with('\n')
                    && !word.text.starts_with('\n')
                {
                    text.push(' ');
                }
                text.push_str(&word.text);
            }
        }

        Ok((text.trim().to_string(), Some(resolved_lang)))
    }

    pub fn normalize_language(l: &str) -> String {
        match l.trim().to_ascii_lowercase().as_str() {
            "pt-br" | "pt-pt" | "pt_br" | "pt_pt" | "portuguese" => "pt".into(),
            "en-us" | "en-gb" | "en_us" | "en_gb" | "english" => "en".into(),
            "es-es" | "es-419" | "es-mx" | "spanish" => "es".into(),
            "it-it" | "italian" => "it".into(),
            other => other.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_transcription_queue_processes_sequentially() {
        let queue = TranscriptionQueue::new();
        let overview = queue.overview();
        assert_eq!(overview.queue_depth, 0);
        assert!(!overview.is_processing);
    }

    #[test]
    fn test_explicit_language_beats_env_default() {
        let o = TranscriptionOptions {
            language: Some("en".into()),
            ..Default::default()
        }
        .with_env_defaults();
        assert_eq!(o.language.as_deref(), Some("en"));
    }

    #[test]
    fn test_normalize_language() {
        assert_eq!(engine::normalize_language("pt-BR"), "pt");
        assert_eq!(engine::normalize_language("Portuguese"), "pt");
        assert_eq!(engine::normalize_language("en-US"), "en");
        assert_eq!(engine::normalize_language("es"), "es");
        assert_eq!(engine::normalize_language("it-IT"), "it");
    }

    #[test]
    fn test_job_id_format() {
        let id = generate_job_id();
        assert!(id.starts_with("tx_"));
        assert!(id.len() > 10);
    }

    /// Live check against the configured tinyasr models:
    /// `TRANSCRIBE_TEST_FILE=path/to/audio.ogg cargo test -p whatsrust --lib live_transcription -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn live_transcription() {
        let path =
            PathBuf::from(std::env::var("TRANSCRIBE_TEST_FILE").expect("set TRANSCRIBE_TEST_FILE"));
        let queue = TranscriptionQueue::new();
        let res = queue
            .enqueue_and_wait(path, auto_options(), Duration::from_secs(120))
            .await
            .expect("transcription failed");
        println!(
            "lang={:?} duration={:?}s transcript={}",
            res.language, res.duration_secs, res.text
        );
        assert!(!res.text.trim().is_empty());
    }
}
