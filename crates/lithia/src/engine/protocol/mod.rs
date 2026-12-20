// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The scheduling protocol: framing, releases, runs and settling (spec §7, §11.4).
//! Its locking and release invariants are stated in spec §11.4.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::engine::sync::{AtomicUsize, Mutex, MutexGuard};

use crate::api::options::resilience::{Fails, Resilience};
use crate::api::task::TaskFuture;
use crate::engine::context::{self, Frame, Target};
use crate::engine::diag::Diag;
use crate::engine::graph::epoch::{Epoch, Epochs, Tokens};
use crate::engine::graph::header::{Header, Kind, chain_root, phase};
use crate::engine::graph::ids::{self, EpochId, NodeId, RunId, Stamp, WriterId};
use crate::engine::graph::lineage::{Lineage, Places};
use crate::engine::graph::node::{Children, NodeRef, Parents};
use crate::engine::graph::sched::entries::{Due, Entries, Entry};
use crate::engine::graph::sched::run_slot::{RunSlot, Served, ServedList, merge_served};
use crate::engine::graph::sched::waves::Wave;
use crate::engine::graph::sched::{Sched, SchedGuard};
use crate::engine::graph::scope::{Scope, ScopeToken};
use crate::engine::graph::sets::WriterSet;
use crate::engine::protocol::batch::{Batch, Deferred};
use crate::engine::run::RunControl;
use crate::{Failure, Site, engine::diag, testing::progress};

pub(crate) mod batch;
mod defer;
pub(crate) mod deliver;
mod lifecycle;
mod link;
mod propagate;
pub(crate) mod reclaim;
mod work;
pub(crate) mod write;

pub(crate) use defer::*;
pub(crate) use deliver::*;
pub(crate) use lifecycle::*;
pub(crate) use link::*;
pub(crate) use propagate::*;
pub(crate) use work::*;
