//! How far the analysis of the library is, for people who wait for it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, Weak};
use std::time::Duration;

use rustycast_store::{LibraryStats, StoreError};
use serde::Serialize;
use utoipa::ToSchema;

use super::analyze::Job;
use crate::app::{App, Event, lock};
use crate::http::auth::Auth;

/// How far the analysis of songs is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, ToSchema)]
pub struct AnalysisProgress {
    /// Songs that are ready since the analysis last had nothing to do.
    pub done: i64,
    /// New or changed songs that still have to be analyzed.
    pub pending: i64,
    /// Songs of an older version that can be played, but have no tempo and key yet.
    pub rhythm_pending: i64,
    /// Files that are being read now. Empty for users who are limited to some stations.
    pub current: Vec<String>,
    /// Roughly how long the rest takes. `null` until a few songs are ready.
    pub seconds_left: Option<f64>,
    /// The music folder is not there, so the analysis waits for it.
    pub waiting: bool,
}

/// Average time of a kind of job. Recent ones count more, because the computer can be busier now.
#[derive(Clone, Copy, Default)]
struct Pace {
    seconds: f64,
    jobs: u32,
}

impl Pace {
    fn add(&mut self, seconds: f64) {
        self.jobs = (self.jobs + 1).min(30);
        self.seconds += (seconds - self.seconds) / f64::from(self.jobs);
    }

    fn known(self) -> Option<f64> {
        (self.jobs >= 3).then_some(self.seconds)
    }
}

#[derive(Default)]
struct Round {
    done: i64,
    current: Vec<(i64, String)>,
    waiting: bool,
    analyze: Pace,
    rhythm: Pace,
}

impl Round {
    fn progress(&self, threads: usize, stats: &LibraryStats) -> AnalysisProgress {
        let (pending, rhythm_pending) = (stats.pending, stats.rhythm_pending);
        // Until there is an average for one kind, the other one is better than nothing.
        let (analyze, rhythm) = (self.analyze.known(), self.rhythm.known());
        let work = analyze.or(rhythm).zip(rhythm.or(analyze));
        let seconds_left = work
            .filter(|_| !self.waiting)
            .map(|(a, r)| (pending as f64 * a + rhythm_pending as f64 * r) / threads.max(1) as f64);
        AnalysisProgress {
            done: self.done,
            pending,
            rhythm_pending,
            current: self.current.iter().map(|c| c.1.clone()).collect(),
            seconds_left,
            waiting: self.waiting,
        }
    }
}

#[derive(Default)]
pub struct AnalysisStatus {
    round: Mutex<Round>,
    changed: AtomicBool,
}

impl AnalysisStatus {
    /// Something about the songs that wait has changed.
    pub fn changed(&self) {
        self.changed.store(true, Ordering::Release);
    }

    pub(super) fn begin(&self, id: i64, path: &str) {
        lock(&self.round).current.push((id, path.to_owned()));
        self.changed();
    }

    /// `time` is `None` if the job failed, because that says nothing about the others.
    pub(super) fn end(&self, id: i64, job: Job, time: Option<Duration>) {
        let mut round = lock(&self.round);
        round.current.retain(|c| c.0 != id);
        round.waiting = false;
        round.done += 1;
        if let Some(time) = time {
            let pace = match job {
                Job::Analyze => &mut round.analyze,
                Job::Rhythm => &mut round.rhythm,
            };
            pace.add(time.as_secs_f64());
        }
        self.changed();
    }

    /// The media folder went away, so the song has to wait.
    pub(super) fn wait(&self, id: i64) {
        let mut round = lock(&self.round);
        round.current.retain(|c| c.0 != id);
        round.waiting = true;
        self.changed();
    }
}

impl AnalysisProgress {
    /// Names of files can come from folders that somebody may not see.
    pub fn visible_to(mut self, auth: &Auth) -> Self {
        if auth.limit().is_some() {
            self.current.clear();
        }
        self
    }
}

impl App {
    pub fn analysis_progress(&self) -> Result<AnalysisProgress, StoreError> {
        let stats = self.store.library_stats()?;
        Ok(lock(&self.analysis.round).progress(self.config.analysis_threads, &stats))
    }
}

/// Tells the panel how far the analysis is, at most once per second, because the songs that are left
/// have to be counted and short ones only take a moment.
pub async fn report_analysis(app: Weak<App>) {
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let Some(app) = app.upgrade().filter(|a| !a.is_stopping()) else { return };
        if !app.analysis.changed.swap(false, Ordering::AcqRel) {
            continue;
        }
        let Ok(progress) = app.blocking(|a| a.analysis_progress()).await else { continue };
        let over = progress.pending + progress.rhythm_pending == 0;
        if over && progress.current.is_empty() {
            let mut round = lock(&app.analysis.round);
            if round.current.is_empty() {
                round.done = 0;
                round.waiting = false;
            }
        }
        app.emit(Event::Analysis { progress });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left(pending: i64, rhythm_pending: i64) -> LibraryStats {
        LibraryStats { pending, rhythm_pending, ..Default::default() }
    }

    fn finish(status: &AnalysisStatus, job: Job, seconds: f64, times: usize) {
        for _ in 0..times {
            status.begin(1, "a.mp3");
            status.end(1, job, Some(Duration::from_secs_f64(seconds)));
        }
    }

    #[test]
    fn the_rest_of_the_time_is_known_after_a_few_songs() {
        let status = AnalysisStatus::default();
        let seconds = |threads, stats| lock(&status.round).progress(threads, &stats).seconds_left;
        finish(&status, Job::Analyze, 4.0, 2);
        assert_eq!(seconds(1, left(10, 0)), None);
        finish(&status, Job::Analyze, 4.0, 1);
        assert_eq!(seconds(1, left(10, 0)), Some(40.0));
        assert_eq!(seconds(2, left(10, 0)), Some(20.0), "two at the same time");
        assert_eq!(seconds(1, left(0, 10)), Some(40.0), "the only average there is");
        finish(&status, Job::Rhythm, 1.0, 3);
        assert_eq!(seconds(1, left(10, 10)), Some(50.0));
    }

    #[test]
    fn failures_count_as_done_but_not_for_the_time() {
        let status = AnalysisStatus::default();
        finish(&status, Job::Analyze, 4.0, 3);
        status.begin(2, "broken.mp3");
        let progress = |status: &AnalysisStatus| lock(&status.round).progress(1, &left(1, 0));
        assert_eq!(progress(&status).current, ["broken.mp3"]);
        status.end(2, Job::Analyze, None);
        let p = progress(&status);
        assert_eq!((p.done, p.current.len(), p.seconds_left), (4, 0, Some(4.0)));
    }

    #[test]
    fn without_the_disk_there_is_nothing_to_estimate() {
        let status = AnalysisStatus::default();
        finish(&status, Job::Analyze, 4.0, 3);
        status.begin(2, "b.mp3");
        status.wait(2);
        let p = lock(&status.round).progress(1, &left(5, 0));
        assert_eq!((p.waiting, p.done, p.seconds_left), (true, 3, None));
        assert!(p.current.is_empty());
        finish(&status, Job::Analyze, 4.0, 1);
        assert!(!lock(&status.round).progress(1, &left(4, 0)).waiting);
    }
}
