//! Background transcriptions (a file, or an entry transcribed again), one at
//! a time in chunks that yield to dictation. Progress is kept in memory.

use anyhow::{anyhow, Result};
use log::{error, info, warn};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::cell::Cell;
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_specta::Event;

use crate::actions::{complete_unless_cancelled, process_transcription_output, PostProcessFailure};
use crate::audio_toolkit::{decode_audio_file, read_wav_samples, save_wav_file};
use crate::language_detection::{LanguageDecision, LanguageSource};
use crate::managers::history::{HistoryEntry, HistoryEntryStats, HistoryManager};
use crate::managers::transcription::{
    panic_payload_message, ChunkControl, Transcription, TranscriptionManager,
};
use crate::notices::{self, Notice, NoticeCode, NoticeSource};
use crate::settings::{get_settings, SttBackend};

/// How often a waiting chunk checks whether dictation has finished.
const DICTATION_POLL: Duration = Duration::from_millis(200);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TranscriptionJobStatus {
    /// Waiting behind another job.
    Queued,
    /// `percent` of the audio is transcribed.
    Running {
        percent: u8,
    },
    /// The entry has its new text, or the job was cancelled.
    Finished,
    Failed {
        error: String,
    },
}

/// A background transcription of one History entry.
#[derive(Clone, Debug, Serialize, Deserialize, Type, tauri_specta::Event)]
pub struct TranscriptionJob {
    pub entry_id: i64,
    pub status: TranscriptionJobStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryStage {
    Transcription,
    PostProcess,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrayRetry {
    pub entry_id: i64,
    pub stage: RetryStage,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JobKind {
    File,
    History,
    Tray(RetryStage),
}

struct Running {
    entry_id: i64,
    cancelled: Arc<AtomicBool>,
}

#[derive(Default)]
struct Jobs {
    /// Entry ids waiting to be transcribed again. They go before files:
    /// someone is waiting on them.
    retries: VecDeque<(i64, JobKind)>,
    /// Only a saved failure of the latest dictation can be retried from the tray.
    tray_retry: Option<TrayRetry>,
    /// Entry ids of files waiting to be transcribed.
    files: VecDeque<i64>,
    running: Option<Running>,
}

impl Jobs {
    fn has(&self, entry_id: i64) -> bool {
        self.running
            .as_ref()
            .is_some_and(|r| r.entry_id == entry_id)
            || self.retries.iter().any(|&(id, _)| id == entry_id)
            || self.files.contains(&entry_id)
    }

    fn is_idle(&self) -> bool {
        self.running.is_none() && self.retries.is_empty() && self.files.is_empty()
    }

    fn enqueue(&mut self, entry_id: i64, kind: JobKind) -> bool {
        if self.has(entry_id) {
            return false;
        }
        if let JobKind::Tray(stage) = kind {
            if self.tray_retry != Some(TrayRetry { entry_id, stage }) {
                return false;
            }
        }
        if kind == JobKind::File {
            self.files.push_back(entry_id);
        } else {
            self.retries.push_back((entry_id, kind));
        }
        true
    }

    /// A retry from History can also resolve the failure shown in the tray.
    /// Never change the menu for a newer dictation.
    fn finish(&mut self, entry_id: i64, result: &Result<JobEnd>) -> bool {
        self.running = None;
        if self.tray_retry.is_none_or(|r| r.entry_id != entry_id) {
            return false;
        }
        if let Ok(JobEnd::Finished {
            post_process_failure,
            ..
        }) = result
        {
            self.tray_retry = post_process_failure.as_ref().map(|_| TrayRetry {
                entry_id,
                stage: RetryStage::PostProcess,
            });
        }
        true
    }

    /// Drops the entry from the queues; whether it was in one.
    fn unqueue(&mut self, entry_id: i64) -> bool {
        let before = self.retries.len() + self.files.len();
        self.retries.retain(|&(id, _)| id != entry_id);
        self.files.retain(|&id| id != entry_id);
        self.retries.len() + self.files.len() != before
    }
}

pub struct TranscriptionJobManager {
    app: AppHandle,
    jobs: Mutex<Jobs>,
    wake: Condvar,
}

impl TranscriptionJobManager {
    /// Starts the thread that runs the jobs.
    pub fn new(app: &AppHandle) -> Arc<Self> {
        let manager = Arc::new(Self {
            app: app.clone(),
            jobs: Mutex::new(Jobs::default()),
            wake: Condvar::new(),
        });
        let runner = Arc::clone(&manager);
        thread::Builder::new()
            .name("transcription-jobs".into())
            .spawn(move || runner.run_jobs())
            .expect("Failed to start the transcription job thread");
        manager
    }

    fn lock(&self) -> MutexGuard<'_, Jobs> {
        self.jobs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Decodes `path` into a recording, then adds it to History and queues
    /// it. The recording exists first, so no entry is ever without audio.
    pub fn transcribe_file(&self, path: PathBuf) -> Result<HistoryEntry> {
        // A malformed file may panic the decoder.
        let samples = catch_unwind(AssertUnwindSafe(|| decode_audio_file(&path))).unwrap_or_else(
            |payload| {
                Err(anyhow!(
                    "Failed to read the file: {}",
                    panic_payload_message(payload.as_ref())
                ))
            },
        )?;
        if samples.is_empty() {
            return Err(anyhow!("The file has no audio"));
        }

        let hm = self.app.state::<Arc<HistoryManager>>();
        let file_name = format!("handy-file-{}.wav", chrono::Utc::now().timestamp_millis());
        let recording = hm.get_audio_file_path(&file_name);
        // Written aside and renamed, so a crash never leaves a partial one.
        let partial = recording.with_extension("wav.partial");
        if let Err(e) = save_wav_file(&partial, &samples)
            .and_then(|()| std::fs::rename(&partial, &recording).map_err(Into::into))
        {
            remove_recording(&partial);
            return Err(e);
        }
        drop(samples);

        let source_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let entry = match hm.save_file_entry(file_name, source_name) {
            Ok(entry) => entry,
            Err(e) => {
                remove_recording(&recording);
                return Err(e);
            }
        };
        info!("Queued file transcription for history entry {}", entry.id);
        self.queue(entry.id, JobKind::File);
        Ok(entry)
    }

    /// Queues the entry to be transcribed again from its recording, ahead
    /// of any file.
    pub fn retry(&self, entry_id: i64) {
        self.queue(entry_id, JobKind::History);
    }

    /// Called before dictation returns the tray to idle.
    pub fn set_tray_retry(&self, retry: Option<TrayRetry>) {
        self.lock().tray_retry = retry;
    }

    /// The retry action the tray should currently offer.
    pub fn tray_retry(&self) -> Option<TrayRetry> {
        self.lock().tray_retry
    }

    /// The menu may still refer to an older dictation.
    pub fn retry_from_tray(&self, entry_id: i64) {
        if let Some(retry) = self.tray_retry().filter(|r| r.entry_id == entry_id) {
            self.queue(entry_id, JobKind::Tray(retry.stage));
        }
    }

    /// Remove the retry action together with its recording.
    pub fn forget_deleted_entry(&self, entry_id: i64) {
        let mut jobs = self.lock();
        if jobs.tray_retry.is_some_and(|r| r.entry_id == entry_id) {
            jobs.tray_retry = None;
            drop(jobs);
            crate::tray::update_tray_menu(&self.app);
        }
    }

    /// Never queue two jobs for the same recording.
    fn queue(&self, entry_id: i64, kind: JobKind) {
        {
            let mut jobs = self.lock();
            if !jobs.enqueue(entry_id, kind) {
                return;
            }
            self.sync_job_active(&jobs);
        }
        self.emit(entry_id, TranscriptionJobStatus::Queued);
        crate::tray::update_tray_menu(&self.app);
        self.wake.notify_one();
    }

    /// Stops the entry's job: a queued one is dropped, a running one stops
    /// before its next chunk.
    pub fn cancel(&self, entry_id: i64) {
        let (was_queued, idle) = {
            let mut jobs = self.lock();
            let was_queued = jobs.unqueue(entry_id);
            if let Some(running) = jobs.running.as_ref().filter(|r| r.entry_id == entry_id) {
                running.cancelled.store(true, Ordering::Release);
            }
            self.sync_job_active(&jobs);
            (was_queued, jobs.is_idle())
        };
        // A running job reports its own end from the job loop; a queued one
        // never reaches it, so it is reported here.
        if was_queued {
            if idle && !crate::tray::dictation_in_progress(&self.app) {
                self.app
                    .state::<Arc<TranscriptionManager>>()
                    .maybe_unload_immediately("background transcription");
            }
            crate::tray::update_tray_menu(&self.app);
            self.emit(entry_id, TranscriptionJobStatus::Finished);
        }
    }

    /// Keeps the model held for as long as any job is queued or running.
    fn sync_job_active(&self, jobs: &Jobs) {
        self.app
            .state::<Arc<TranscriptionManager>>()
            .set_job_active(!jobs.is_idle());
    }

    fn emit(&self, entry_id: i64, status: TranscriptionJobStatus) {
        if let Err(e) = (TranscriptionJob { entry_id, status }).emit(&self.app) {
            error!("Failed to emit transcription job event: {}", e);
        }
    }

    fn run_jobs(&self) {
        loop {
            let (entry_id, kind, cancelled) = {
                let mut jobs = self.lock();
                let (entry_id, kind) = loop {
                    if let Some(job) = jobs
                        .retries
                        .pop_front()
                        .or_else(|| jobs.files.pop_front().map(|id| (id, JobKind::File)))
                    {
                        break job;
                    }
                    jobs = self
                        .wake
                        .wait(jobs)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                };
                let cancelled = Arc::new(AtomicBool::new(false));
                jobs.running = Some(Running {
                    entry_id,
                    cancelled: Arc::clone(&cancelled),
                });
                (entry_id, kind, cancelled)
            };
            self.emit(entry_id, TranscriptionJobStatus::Running { percent: 0 });

            // A panic fails only this job; the rest of the loop still has to
            // run, or the model would stay held and the queue stuck.
            let result = catch_unwind(AssertUnwindSafe(|| {
                self.run_job(entry_id, kind, &cancelled)
            }))
            .unwrap_or_else(|payload| Err(crashed(payload.as_ref())));

            let (idle, current_retry) = {
                let mut jobs = self.lock();
                let current = jobs.finish(entry_id, &result);
                self.sync_job_active(&jobs);
                (jobs.is_idle(), current)
            };
            let tm = self.app.state::<Arc<TranscriptionManager>>();
            if idle {
                // A dictation under way unloads the model itself when it ends.
                if !crate::tray::dictation_in_progress(&self.app) {
                    tm.maybe_unload_immediately("background transcription");
                }
                crate::tray::update_tray_menu(&self.app);
            }
            let from_tray = matches!(kind, JobKind::Tray(_));
            let source = if from_tray {
                NoticeSource::Dictation
            } else {
                NoticeSource::File
            };
            let status = match result {
                Err(e) if !cancelled.load(Ordering::Acquire) => {
                    warn!("Transcription of history entry {} failed: {}", entry_id, e);
                    if !from_tray || current_retry {
                        let code = if from_tray {
                            NoticeCode::TranscriptionFailed
                        } else {
                            NoticeCode::FileTranscriptionFailed
                        };
                        notices::raise_without_overlay(
                            &self.app,
                            Notice::new(code, source).with_detail(e.to_string()),
                        );
                    }
                    TranscriptionJobStatus::Failed {
                        error: e.to_string(),
                    }
                }
                Ok(JobEnd::Finished {
                    post_process_failure,
                    text,
                }) => {
                    if current_retry {
                        notices::clear(&self.app, NoticeSource::Dictation);
                    }
                    if !from_tray {
                        notices::clear(&self.app, NoticeSource::File);
                    }
                    // A recovered transcript is useful even if the next stage fails.
                    // A failed post-processing-only retry produced nothing new.
                    let recovered = post_process_failure.is_none()
                        || kind == JobKind::Tray(RetryStage::Transcription);
                    if let Some(failure) = post_process_failure {
                        if !from_tray || current_retry {
                            notices::raise_without_overlay(
                                &self.app,
                                Notice::new(NoticeCode::FilePostProcessFailed, source)
                                    .with_detail(failure.detail),
                            );
                        }
                    }
                    if recovered
                        && from_tray
                        && current_retry
                        && !crate::tray::dictation_in_progress(&self.app)
                    {
                        if let Err(e) = self.app.clipboard().write_text(text) {
                            error!("Failed to copy retried transcript: {e}");
                            notices::raise_without_overlay(
                                &self.app,
                                Notice::new(NoticeCode::PasteFailed, source)
                                    .with_detail(e.to_string()),
                            );
                        }
                    }
                    TranscriptionJobStatus::Finished
                }
                _ => TranscriptionJobStatus::Finished,
            };
            self.emit(entry_id, status);
        }
    }

    fn run_job(&self, entry_id: i64, kind: JobKind, cancelled: &AtomicBool) -> Result<JobEnd> {
        let hm = self.app.state::<Arc<HistoryManager>>();
        let entry = tauri::async_runtime::block_on(hm.get_entry_by_id(entry_id))?
            .ok_or_else(|| anyhow!("History entry {} not found", entry_id))?;
        let (text, language, transcription_duration_ms) = if kind
            == JobKind::Tray(RetryStage::PostProcess)
        {
            let language = entry.language_source.map(|source| LanguageDecision {
                language: entry.language,
                source,
            });
            (
                entry.transcription_text,
                language,
                entry.transcription_duration_ms,
            )
        } else {
            let start = std::time::Instant::now();
            let Some(Transcription { text, language }) = self.transcribe(&hm, &entry, cancelled)?
            else {
                return Ok(JobEnd::Cancelled);
            };
            (text, language, Some(start.elapsed().as_millis() as i64))
        };
        if text.trim().is_empty() {
            return Err(anyhow!("Recording contains no speech"));
        }
        if cancelled.load(Ordering::Acquire) {
            return Ok(JobEnd::Cancelled);
        }

        let Some(processed) = tauri::async_runtime::block_on(complete_unless_cancelled(
            process_transcription_output(&self.app, &text, entry.post_process_requested),
            || cancelled.load(Ordering::Acquire),
        )) else {
            return Ok(JobEnd::Cancelled);
        };
        // Post-processing can take a while; a cancel during it still wins.
        if cancelled.load(Ordering::Acquire) {
            return Ok(JobEnd::Cancelled);
        }
        hm.update_transcription(
            entry.id,
            text,
            processed.post_processed_text,
            processed.post_process_prompt,
            language,
            HistoryEntryStats {
                transcription_duration_ms,
                post_process_duration_ms: processed.post_process_duration_ms,
                post_process_prompt_tokens: processed.post_process_prompt_tokens,
                post_process_completion_tokens: processed.post_process_completion_tokens,
                post_process_total_tokens: processed.post_process_total_tokens,
            },
        )?;
        Ok(JobEnd::Finished {
            post_process_failure: processed.post_process_failure,
            text: processed.final_text,
        })
    }

    fn transcribe(
        &self,
        hm: &HistoryManager,
        entry: &HistoryEntry,
        cancelled: &AtomicBool,
    ) -> Result<Option<Transcription>> {
        let samples = read_wav_samples(hm.get_audio_file_path(&entry.file_name))
            .map_err(|e| anyhow!("Failed to load audio: {}", e))?;
        if samples.is_empty() {
            return Err(anyhow!("Recording has no audio samples"));
        }

        let control = Control {
            manager: self,
            entry_id: entry.id,
            cancelled,
            percent: Cell::new(0),
        };
        let settings = get_settings(&self.app);
        if settings.stt_backend == SttBackend::OpenRouter {
            let provider = settings
                .active_stt_provider()
                .cloned()
                .ok_or_else(|| anyhow!("No STT provider is selected"))?;
            let api_key = settings
                .stt_api_keys
                .get(&provider.id)
                .cloned()
                .unwrap_or_default();
            let model = settings
                .stt_models
                .get(&provider.id)
                .cloned()
                .unwrap_or_default();
            let selected_language = settings.selected_language.clone();
            let Some(result) = tauri::async_runtime::block_on(complete_unless_cancelled(
                crate::stt_client::transcribe_openrouter(
                    &provider,
                    api_key,
                    &model,
                    &samples,
                    Some(selected_language.clone()),
                ),
                || cancelled.load(Ordering::Acquire),
            )) else {
                return Ok(None);
            };
            let text = result.map_err(anyhow::Error::msg)?;
            control.progress(samples.len(), samples.len());
            let language = if selected_language.is_empty() || selected_language == "auto" {
                None
            } else {
                Some(LanguageDecision {
                    language: Some(selected_language),
                    source: LanguageSource::Selected,
                })
            };
            Ok(Some(Transcription { text, language }))
        } else {
            self.app
                .state::<Arc<TranscriptionManager>>()
                .transcribe_in_chunks(samples, &control)
        }
    }
}

/// A cancelled job changes no notices.
enum JobEnd {
    Finished {
        post_process_failure: Option<PostProcessFailure>,
        text: String,
    },
    Cancelled,
}

/// Best-effort cleanup; the caller is already reporting the failure.
fn remove_recording(path: &Path) {
    if let Err(e) = std::fs::remove_file(path) {
        if e.kind() != std::io::ErrorKind::NotFound {
            error!("Failed to remove {}: {}", path.display(), e);
        }
    }
}

fn crashed(payload: &(dyn std::any::Any + Send)) -> anyhow::Error {
    anyhow!("Transcription crashed: {}", panic_payload_message(payload))
}

struct Control<'a> {
    manager: &'a TranscriptionJobManager,
    entry_id: i64,
    cancelled: &'a AtomicBool,
    /// The last percent reported; the job starts at 0.
    percent: Cell<u8>,
}

impl ChunkControl for Control<'_> {
    fn proceed(&self) -> bool {
        // Dictation goes first: wait out a recording and its transcription.
        // A chunk started while a stream is open would end that stream.
        loop {
            if self.cancelled.load(Ordering::Acquire) {
                return false;
            }
            if !crate::tray::dictation_in_progress(&self.manager.app) {
                return true;
            }
            thread::sleep(DICTATION_POLL);
        }
    }

    fn progress(&self, done: usize, total: usize) {
        // The chunk a cancel caught still finishes; don't report it as running.
        if self.cancelled.load(Ordering::Acquire) {
            return;
        }
        let percent = (done * 100 / total.max(1)).min(100) as u8;
        if self.percent.replace(percent) == percent {
            return;
        }
        self.manager
            .emit(self.entry_id, TranscriptionJobStatus::Running { percent });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed_dictation(entry_id: i64) -> TrayRetry {
        TrayRetry {
            entry_id,
            stage: RetryStage::Transcription,
        }
    }

    #[test]
    fn tray_retry_targets_only_the_failed_entry_and_rejects_double_clicks() {
        let mut jobs = Jobs {
            tray_retry: Some(failed_dictation(3)),
            ..Jobs::default()
        };
        let retry = JobKind::Tray(RetryStage::Transcription);
        assert!(!jobs.enqueue(2, retry));
        assert!(jobs.enqueue(3, retry));
        assert!(!jobs.enqueue(3, retry));
        assert!(!jobs.enqueue(3, JobKind::History));
        assert!(jobs.unqueue(3));
        assert!(jobs.enqueue(3, retry));
    }

    #[test]
    fn only_unfinished_stages_remain_retryable() {
        let mut jobs = Jobs {
            tray_retry: Some(failed_dictation(1)),
            ..Jobs::default()
        };
        assert!(jobs.finish(1, &Err(anyhow!("429"))));
        assert!(jobs.finish(1, &Ok(JobEnd::Cancelled)));
        assert_eq!(jobs.tray_retry, Some(failed_dictation(1)));
        assert!(jobs.finish(
            1,
            &Ok(JobEnd::Finished {
                post_process_failure: Some(PostProcessFailure { detail: None }),
                text: "raw".into(),
            })
        ));
        assert!(!jobs.enqueue(1, JobKind::Tray(RetryStage::Transcription)));
        assert!(jobs.enqueue(1, JobKind::Tray(RetryStage::PostProcess)));
        jobs.retries.pop_front();
        let success = Ok(JobEnd::Finished {
            post_process_failure: None,
            text: "clean".into(),
        });
        assert!(jobs.finish(1, &success));
        assert_eq!(jobs.tray_retry, None);
        jobs.tray_retry = Some(failed_dictation(2));
        assert!(!jobs.finish(1, &success));
        assert_eq!(jobs.tray_retry, Some(failed_dictation(2)));
    }
}
