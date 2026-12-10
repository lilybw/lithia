// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Counts lithia's trace events about letting go, for the runner's `--counters`: sweeps and what they
//! walk, falls of support, the ones that become candidates, and the trials they start.

use std::sync::Mutex;
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};

/// What one case's events added up to.
#[derive(Clone, Copy, Debug, Default)]
pub struct Counts {
    pub sweeps: u64,
    /// Starting points the sweeps were raised from.
    pub sweep_starts: u64,
    pub sweep_walked: u64,
    pub sweep_released: u64,
    /// Support counts that fell, and of those, the ones that left a node a candidate for a trial.
    pub falls: u64,
    pub candidates: u64,
    pub trials: u64,
    pub trial_walked: u64,
    pub trial_released: u64,
    /// Trials that met an older one and handed it their candidates.
    pub trials_stopped: u64,
    /// Counts that rose from zero, the nodes their walks down visited, and the most one walk visited.
    pub rises: u64,
    pub rise_walked: u64,
    pub rise_most: u64,
}

static COUNTS: Mutex<Counts> = Mutex::new(Counts {
    sweeps: 0,
    sweep_starts: 0,
    sweep_walked: 0,
    sweep_released: 0,
    falls: 0,
    candidates: 0,
    trials: 0,
    trial_walked: 0,
    trial_released: 0,
    trials_stopped: 0,
    rises: 0,
    rise_walked: 0,
    rise_most: 0,
});

/// Counts lithia's events from now on; call once, before any node exists.
pub fn install() {
    let only: tracing_subscriber::filter::Targets =
        tracing_subscriber::filter::Targets::new().with_target("lithia", tracing::Level::TRACE);
    let subscriber = tracing_subscriber::registry().with(Counting.with_filter(only));
    tracing::subscriber::set_global_default(subscriber).expect("no other subscriber");
}

/// What was counted since the last call, which starts the count again.
pub fn take() -> Counts {
    std::mem::take(&mut *COUNTS.lock().unwrap())
}

impl Counts {
    /// One line for the runner's output: `counters deep: …`.
    pub fn line(&self, case: &str) -> String {
        let per = |total: u64, count: u64| -> f64 { if count == 0 { 0.0 } else { total as f64 / count as f64 } };
        format!(
            "counters {case}: sweeps {} from {} starting points, {} walked ({:.1} each), {} let go; falls {}, \
             candidates {} ({:.2}% of falls); trials {}, {} walked ({:.1} each), {} let go, {} stopped by another; \
             rises {}, {} walked ({:.1} each, at most {})",
            self.sweeps,
            self.sweep_starts,
            self.sweep_walked,
            per(self.sweep_walked, self.sweeps),
            self.sweep_released,
            self.falls,
            self.candidates,
            100.0 * per(self.candidates, self.falls),
            self.trials,
            self.trial_walked,
            per(self.trial_walked, self.trials),
            self.trial_released,
            self.trials_stopped,
            self.rises,
            self.rise_walked,
            per(self.rise_walked, self.rises),
            self.rise_most,
        )
    }
}

struct Counting;

impl<S: tracing::Subscriber> Layer<S> for Counting {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        let mut fields: Fields = Fields::default();
        event.record(&mut fields);
        let value = |name: &str| -> u64 {
            fields.values.iter().find(|(n, _): &&(&str, u64)| *n == name).map_or(0, |(_, v): &(&str, u64)| *v)
        };
        let mut counts: std::sync::MutexGuard<'_, Counts> = COUNTS.lock().unwrap();
        match fields.message.as_str() {
            "lithia: sweep" => {
                counts.sweeps += 1;
                counts.sweep_starts += value("raised");
                counts.sweep_walked += value("walked");
                counts.sweep_released += value("released");
            }
            "lithia: falls" => {
                counts.falls += value("falls");
                counts.candidates += value("candidates");
                counts.rises += value("rises");
                counts.rise_walked += value("rise_walked");
                counts.rise_most = counts.rise_most.max(value("rise_most"));
            }
            "lithia: trial" => {
                counts.trials += 1;
                counts.trial_walked += value("walked");
                counts.trial_released += value("released");
                counts.trials_stopped += value("stopped");
            }
            _ => {}
        }
    }
}

/// An event's message and its numeric fields.
#[derive(Default)]
struct Fields {
    message: String,
    values: Vec<(&'static str, u64)>,
}

impl Visit for Fields {
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.values.push((field.name(), value));
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.values.push((field.name(), value.max(0) as u64));
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.values.push((field.name(), u64::from(value)));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        }
    }
}
