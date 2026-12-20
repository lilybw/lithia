// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Runs of node bodies, generator yields, and lithia tasks (spec §3.6, §6.2, §7.3, §9.1).

use std::any::Any;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::{Context, Poll, Waker};

use crate::engine::sync::{AtomicBool, Mutex, MutexGuard};

use crate::NodeValue;
use crate::api::site::SiteKey;
use crate::engine::context::{self, Frame, Target};
use crate::engine::graph::epoch::Tokens;
use crate::engine::graph::header::Header;
use crate::engine::graph::ids::{Atomic, NodeId, RunId, Stamp};
use crate::engine::graph::lineage::Lineage;
use crate::engine::graph::node::{
    AsyncFn, Body, BoxFut, Code, Commit, Displaced, GenFn, Node, NodeRef, SyncFn, WeakNodeRef,
};
use crate::engine::graph::scope::Scope;
use crate::engine::protocol::batch::Batch;
use crate::engine::protocol::{self, End, Outcome};

mod control;
pub(crate) mod emit;
mod future;
mod task;
mod yielder;

pub(crate) use control::*;
pub(crate) use future::*;
pub use task::*;
pub use yielder::*;
