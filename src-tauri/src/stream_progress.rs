//! Effective progress tracking for model streams.
//!
//! Transport activity (SSE comments, pings, empty deltas, role/usage updates,
//! orphan start events) keeps a connection alive but is *not* meaningful model
//! output. Separate deadlines: a first-progress timeout applies until the
//! first non-empty progress tick; a stall timeout applies after that. Waiting
//! on a local tool or user approval pauses the model clock; slower verified
//! reasoning routes may opt into a dedicated budget with a finite total.
use std::time::{Duration, Instant};

/// Default first-progress budget after the stream has started.
pub const DEFAULT_FIRST_PROGRESS: Duration = Duration::from_secs(60);
/// Default gap after the first meaningful progress before the stream is
/// considered stalled.
pub const DEFAULT_STALL: Duration = Duration::from_secs(180);
/// Slow verified reasoning routes may use this independent first budget.
pub const DEFAULT_SLOW_FIRST_PROGRESS: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamTimeout {
    /// No meaningful progress within the first-progress budget.
    FirstOutput,
    /// Meaningful progress started but then stopped for the stall budget.
    Stall,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Budget {
    First(Duration),
    Stall(Duration),
}

/// What an observed event means for model progress.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamTick<'a> {
    /// Heartbeat-only activity: no meaningful progress.
    Transport,
    /// Non-empty text, reasoning or tool-argument deltas, media, citations,
    /// or a supplier job accepted with a real id. Refreshes the progress clock.
    Progress,
    /// Waiting on a local tool or user approval: the model clock pauses.
    Pause(&'a str),
    /// The pause ended; model streaming resumed.
    Resume,
}

#[derive(Debug)]
pub struct StreamProgress {
    /// Clock time of the last observed tick, for accumulating model time.
    last_instant: Instant,
    /// Time the model clock has actually run (pauses excluded).
    model_elapsed: Duration,
    /// Model-clock value at the most recent meaningful progress.
    last_progress_elapsed: Option<Duration>,
    budget: Budget,
    paused_for: Option<String>,
    paused_at: Option<Instant>,
}

impl StreamProgress {
    pub fn new(now: Instant) -> Self {
        Self {
            last_instant: now,
            model_elapsed: Duration::ZERO,
            last_progress_elapsed: None,
            budget: Budget::First(DEFAULT_FIRST_PROGRESS),
            paused_for: None,
            paused_at: None,
        }
    }

    /// A verified slow reasoning route may use a dedicated first budget.
    pub fn with_slow_budget(mut self, slow: bool) -> Self {
        if slow {
            self.budget = Budget::First(DEFAULT_SLOW_FIRST_PROGRESS);
        }
        self
    }

    /// Whether the model clock is paused (waiting on a local tool/approval).
    pub fn is_paused(&self) -> bool {
        self.paused_for.is_some()
    }

    /// Why the model clock is paused, if it is.
    pub fn paused_for(&self) -> Option<&str> {
        self.paused_for.as_deref()
    }

    /// Time spent paused, which never counts against the model budget.
    pub fn paused_elapsed(&self, now: Instant) -> Duration {
        match self.paused_at {
            Some(at) => now.saturating_duration_since(at),
            None => Duration::ZERO,
        }
    }

    /// Feed one observed tick. Returns which deadline elapsed, if any.
    pub fn tick(&mut self, now: Instant, tick: StreamTick<'_>) -> Option<StreamTimeout> {
        match tick {
            StreamTick::Pause(reason) => {
                if self.paused_at.is_none() {
                    self.paused_for = Some(reason.to_string());
                    self.paused_at = Some(now);
                }
                None
            }
            StreamTick::Resume => {
                // Paused time is never included: restart the delta bookkeeping
                // at the resume instant.
                self.last_instant = now;
                self.paused_at = None;
                self.paused_for = None;
                None
            }
            StreamTick::Transport => {
                if self.paused_at.is_some() {
                    return None;
                }
                self.accumulate(now);
                self.deadline()
            }
            StreamTick::Progress => {
                if self.paused_at.is_some() {
                    return None;
                }
                self.accumulate(now);
                if self.last_progress_elapsed.is_none() {
                    self.budget = Budget::Stall(DEFAULT_STALL);
                }
                self.last_progress_elapsed = Some(self.model_elapsed);
                None
            }
        }
    }

    fn accumulate(&mut self, now: Instant) {
        let delta = now.saturating_duration_since(self.last_instant);
        self.model_elapsed += delta;
        self.last_instant = now;
    }

    /// Stall budget counts from the most recent meaningful progress; the first
    /// budget from the stream start. Only non-paused model time is measured.
    fn deadline(&self) -> Option<StreamTimeout> {
        if self.paused_at.is_some() {
            return None;
        }
        let (elapsed, budget) = match self.budget {
            Budget::First(budget) => (self.model_elapsed, budget),
            Budget::Stall(budget) => (
                self.model_elapsed.saturating_sub(
                    self.last_progress_elapsed.unwrap_or(Duration::ZERO),
                ),
                budget,
            ),
        };
        (elapsed >= budget).then(|| match self.budget {
            Budget::First(_) => StreamTimeout::FirstOutput,
            Budget::Stall(_) => StreamTimeout::Stall,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(millis: u64) -> Instant {
        Instant::now() + Duration::from_millis(millis)
    }

    #[test]
    fn heartbeats_never_count_as_first_progress() {
        let start = Instant::now();
        let mut p = StreamProgress::new(start);
        for i in 1..=5 {
            // One transport tick per 10s; the first-progress deadline is 60s.
            assert_eq!(
                p.tick(start + Duration::from_secs(i * 10), StreamTick::Transport),
                None
            );
        }
        // 50s of heartbeats: still inside the first budget.
        assert_eq!(
            p.tick(start + Duration::from_secs(59), StreamTick::Transport),
            None
        );
        // After 60s of heartbeats only, the first-output deadline fires.
        assert_eq!(
            p.tick(start + Duration::from_secs(61), StreamTick::Transport),
            Some(StreamTimeout::FirstOutput)
        );
    }

    #[test]
    fn slow_reasoning_with_real_progress_keeps_the_connection_alive() {
        let start = Instant::now();
        let mut p = StreamProgress::new(start).with_slow_budget(true);
        for i in 1..=5 {
            // A real reasoning delta every 55s within the 300s slow budget.
            let now = start + Duration::from_secs(i * 55);
            assert_eq!(p.tick(now, StreamTick::Progress), None);
        }
        // Stall budget (180s) applies after the first progress; a quiet gap
        // beyond it must be detected, even under the slow budget.
        let last = start + Duration::from_secs(5 * 55);
        assert_eq!(
            p.tick(last + Duration::from_secs(181), StreamTick::Transport),
            Some(StreamTimeout::Stall)
        );
    }

    #[test]
    fn approval_pauses_do_not_consume_the_model_clock() {
        let start = Instant::now();
        let mut p = StreamProgress::new(start);
        assert_eq!(p.tick(start + Duration::from_secs(10), StreamTick::Progress), None);
        // A tool approval waits longer than the first budget, but the model
        // clock is paused the whole time.
        assert_eq!(
            p.tick(start + Duration::from_secs(20), StreamTick::Pause("tool")),
            None
        );
        assert_eq!(
            p.tick(start + Duration::from_secs(500), StreamTick::Pause("tool")),
            None,
            "still paused"
        );
        assert_eq!(p.paused_elapsed(start + Duration::from_secs(500)), Duration::from_secs(480));
        // Resume: only model time after resume counts against the stall budget.
        assert_eq!(p.tick(start + Duration::from_secs(501), StreamTick::Resume), None);
        assert_eq!(
            p.tick(start + Duration::from_secs(501 + 179), StreamTick::Transport),
            None
        );
        assert_eq!(
            p.tick(start + Duration::from_secs(501 + 181), StreamTick::Transport),
            Some(StreamTimeout::Stall)
        );
    }

    #[test]
    fn partial_content_then_stall_is_a_stall_not_a_first_timeout() {
        let start = Instant::now();
        let mut p = StreamProgress::new(start);
        assert_eq!(p.tick(start + Duration::from_secs(30), StreamTick::Progress), None);
        // 61s later with no progress: the first-output budget no longer applies.
        assert_eq!(
            p.tick(start + Duration::from_secs(30 + 61), StreamTick::Transport),
            None
        );
        // A full stall window from the last progress fires Stall.
        let last = start + Duration::from_secs(30);
        assert_eq!(
            p.tick(last + Duration::from_secs(181), StreamTick::Transport),
            Some(StreamTimeout::Stall)
        );
    }

    #[test]
    fn empty_terminal_state_without_progress_stays_in_first_budget() {
        let start = Instant::now();
        let mut p = StreamProgress::new(start);
        // No progress ever: a long sequence of empty/transport events ends in
        // FirstOutput, and the stream owner turns it into the terminal state.
        let first = p.tick(start + Duration::from_secs(60), StreamTick::Transport);
        assert_eq!(first, Some(StreamTimeout::FirstOutput));
        assert_eq!(p.last_progress_elapsed, None);
    }
}