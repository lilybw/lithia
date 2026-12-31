// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The time a node that is to be culled has for its last emission, kept by each task that may make it (spec §10.1).

use std::pin::Pin;
use std::task::Context;

use tokio::time::Instant;

use crate::engine::graph::node::NodeRef;
use crate::engine::lifetime::ending;

/// When it rings, and what is ready then.
type Alarm = (Instant, Pin<Box<dyn Future<Output = ()> + Send>>);

/// Wakes its task as that time ends, from when the task first finds its node marked.
#[derive(Default)]
pub(super) struct TimeForLastEmission(Option<Alarm>);

impl TimeForLastEmission {
    /// Whether the time of `node`, whose work the task polled with `cx` does, is over, so that the node ends with this
    /// poll; wakes the task as it is.
    pub(super) fn is_over(&mut self, node: &NodeRef, cx: &mut Context<'_>) -> bool {
        let ends_at: Option<Instant> = ending::time_ends_at(node);
        // The mark may have been lifted, or the node marked anew, since.
        if self.0.as_ref().map(|(rings_at, _): &Alarm| *rings_at) != ends_at {
            self.0 = ends_at.map(alarm_at);
        }
        self.0.as_mut().is_some_and(|(_, rings): &mut Alarm| rings.as_mut().poll(cx).is_ready())
            && ending::time_is_over(node)
    }
}

#[cfg(not(lithia_loom))]
fn alarm_at(ends_at: Instant) -> Alarm {
    (ends_at, Box::pin(tokio::time::sleep_until(ends_at)))
}

/// In a model it rings at once, if `testing::no_time_for_last_emissions` said so, and never otherwise.
#[cfg(lithia_loom)]
fn alarm_at(ends_at: Instant) -> Alarm {
    let has_no_time: bool = crate::testing::last_emissions_have_no_time();
    (ends_at, if has_no_time { Box::pin(std::future::ready(())) } else { Box::pin(std::future::pending()) })
}
