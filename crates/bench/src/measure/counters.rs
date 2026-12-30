// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Counts lithia's trace events about rises from zero, for the runner's `--counters` (spec §10.1, §12).

use std::sync::Mutex;
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};

/// What one case's events added up to.
#[derive(Clone, Copy, Debug, Default)]
pub struct Counts {
    /// Counts that rose from zero, the nodes their walks down visited, and the most one walk visited.
    pub rises: u64,
    pub rise_walked: u64,
    pub rise_most: u64,
}

static COUNTS: Mutex<Counts> = Mutex::new(Counts { rises: 0, rise_walked: 0, rise_most: 0 });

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
        let each: f64 = self.rise_walked as f64 / self.rises.max(1) as f64;
        format!(
            "counters {case}: rises {}, {} walked ({each:.1} each, at most {})",
            self.rises, self.rise_walked, self.rise_most,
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
        if fields.message == "lithia: rises" {
            let mut counts: std::sync::MutexGuard<'_, Counts> = COUNTS.lock().unwrap();
            counts.rises += value("rises");
            counts.rise_walked += value("walked");
            counts.rise_most = counts.rise_most.max(value("most"));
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

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        }
    }
}
