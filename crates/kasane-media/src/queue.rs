//! Sequential export queue (UI-independent), same semantics as
//! Kirihari's queue: jobs run strictly one at a time in order, a
//! failed job does not stop the queue, and cancelling stops the
//! current job and marks every remaining job cancelled.

use crate::deliver::ExportReport;
use crate::export::{export_mp4_parallel, ExportSettings};
use crate::tools::FfmpegTools;
use crate::MediaError;
use kasane_core::{Id, Project};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub enum JobState {
    Pending,
    Running,
    Done,
    Failed(String),
    Cancelled,
}

#[derive(Debug, Clone, PartialEq)]
pub enum QueueEvent {
    Started { index: usize },
    Progress { index: usize, fraction: f64 },
    Finished { index: usize, state: JobState },
}

/// Generic sequential runner (unit-testable without ffmpeg).
/// Cancellation is driven by the shared `cancel` flag: when set,
/// the current job is expected to abort and no further jobs start.
pub fn run_queue<T>(
    jobs: &[T],
    cancel: &AtomicBool,
    runner: &mut dyn FnMut(&T, &AtomicBool, &mut dyn FnMut(f64)) -> Result<(), String>,
    on_event: &mut dyn FnMut(QueueEvent),
) -> Vec<JobState> {
    let mut states = vec![JobState::Pending; jobs.len()];
    for (index, job) in jobs.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            states[index] = JobState::Cancelled;
            on_event(QueueEvent::Finished {
                index,
                state: JobState::Cancelled,
            });
            continue;
        }
        states[index] = JobState::Running;
        on_event(QueueEvent::Started { index });
        let result = runner(job, cancel, &mut |fraction| {
            on_event(QueueEvent::Progress { index, fraction });
        });
        let state = match result {
            Ok(()) => JobState::Done,
            Err(_) if cancel.load(Ordering::Relaxed) => JobState::Cancelled,
            Err(message) => JobState::Failed(message),
        };
        states[index] = state.clone();
        on_event(QueueEvent::Finished { index, state });
    }
    states
}

/// One queued export: a project snapshot (taken by the caller
/// so editing can continue), the comp to render, destination
/// (a file, or a folder for PNG sequences) and deliver settings
/// (format and frame range included).
#[derive(Debug, Clone)]
pub struct ExportJob {
    pub project: Project,
    pub comp_id: Id,
    pub out_path: PathBuf,
    pub settings: ExportSettings,
    /// Frame-parallel render workers (0 = CPU count).
    pub workers: usize,
}

#[derive(Debug, Clone)]
pub struct ExportJobOutcome {
    pub state: JobState,
    pub report: Option<ExportReport>,
}

/// Runs export jobs sequentially through the frame-parallel
/// renderer + deliver encoder. The shared `cancel` flag stops
/// the current job and the rest of the queue.
pub fn run_export_queue(
    tools: &FfmpegTools,
    jobs: &[ExportJob],
    cancel: &Arc<AtomicBool>,
    on_event: &mut dyn FnMut(QueueEvent),
) -> Vec<ExportJobOutcome> {
    let mut reports: Vec<Option<ExportReport>> = vec![None; jobs.len()];
    let mut index_counter = 0usize;
    let states = run_queue(
        jobs,
        cancel,
        &mut |job, _cancel, progress| {
            let index = index_counter;
            index_counter += 1;
            let total_hint = job
                .project
                .comp(job.comp_id)
                .map(|c| {
                    let duration = c.duration_frames.max(1);
                    match job.settings.frame_range {
                        Some((s, e)) => {
                            (e.clamp(0, duration) - s.clamp(0, duration)).max(1) as usize
                        }
                        None => duration as usize,
                    }
                })
                .unwrap_or(1);
            match export_mp4_parallel(
                tools,
                &job.project,
                job.comp_id,
                &job.out_path,
                &job.settings,
                job.workers,
                cancel,
                &mut |done, total| {
                    let total = if total > 0 { total } else { total_hint };
                    progress(done as f64 / total.max(1) as f64);
                },
            ) {
                Ok(report) => {
                    reports[index] = Some(report);
                    Ok(())
                }
                Err(MediaError::Cancelled) => Err(MediaError::Cancelled.to_string()),
                Err(e) => Err(e.to_string()),
            }
        },
        on_event,
    );
    states
        .into_iter()
        .zip(reports)
        .map(|(state, report)| ExportJobOutcome { state, report })
        .collect()
}
