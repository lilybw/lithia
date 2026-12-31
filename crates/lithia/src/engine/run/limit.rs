// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The time a node that is to be culled has for its last emission, kept by each task that may make it (spec §10.1).

#[cfg(not(lithia_loom))]
use std::any::Any;
#[cfg(not(lithia_loom))]
use std::future::Future;
#[cfg(not(lithia_loom))]
use std::panic::catch_unwind;
#[cfg(not(lithia_loom))]
use std::pin::Pin;
use std::task::Context;

#[cfg(not(lithia_loom))]
use tokio::time::{Instant, Sleep};

use crate::engine::graph::node::NodeRef;
use crate::engine::lifetime::ending;

/// Wakes its task as that time ends, from when the task first finds its node marked.
#[derive(Default)]
pub(super) struct TimeForLastEmission {
    #[cfg(not(lithia_loom))]
    alarm: Option<Pin<Box<Sleep>>>,
    /// The task's runtime was found to have no timers: its nodes have no limit.
    #[cfg(not(lithia_loom))]
    has_no_timers: bool,
}

impl TimeForLastEmission {
    /// Whether the time of `node`, whose work the task polled with `cx` does, is over, so that the node ends with this
    /// poll; wakes the task as it is.
    #[cfg(not(lithia_loom))]
    pub(super) fn is_over(&mut self, node: &NodeRef, cx: &mut Context<'_>) -> bool {
        let ends_at: Option<Instant> = if self.has_no_timers { None } else { ending::time_ends_at(node) };
        // The mark may have been lifted, or the node marked anew, since.
        if self.alarm.as_ref().map(|alarm: &Pin<Box<Sleep>>| alarm.deadline()) != ends_at {
            // Only the attempt tells whether a runtime has timers.
            let sleep: Option<Result<Sleep, Box<dyn Any + Send>>> =
                ends_at.map(|ends_at: Instant| catch_unwind(|| tokio::time::sleep_until(ends_at)));
            self.has_no_timers = matches!(sleep, Some(Err(_)));
            self.alarm = sleep.and_then(Result::ok).map(Box::pin);
        }
        self.alarm.as_mut().is_some_and(|alarm: &mut Pin<Box<Sleep>>| alarm.as_mut().poll(cx).is_ready())
            && ending::time_is_over(node)
    }

    /// In a model the time is over at once, if `testing::no_time_for_last_emissions` said so, and never otherwise.
    #[cfg(lithia_loom)]
    pub(super) fn is_over(&mut self, node: &NodeRef, _: &mut Context<'_>) -> bool {
        crate::testing::last_emissions_have_no_time() && ending::time_is_over(node)
    }
}
