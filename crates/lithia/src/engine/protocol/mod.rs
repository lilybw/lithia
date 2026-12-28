// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The scheduling protocol: framing, releases, runs and settling (spec §7, §11.4).
//! Its locking and release invariants are stated in spec §11.4.

pub(crate) mod after_unlock;
pub(crate) mod batch;
pub(crate) mod defer;
pub(crate) mod deliver;
pub(crate) mod first_poll;
pub(crate) mod lifecycle;
pub(crate) mod link;
pub(crate) mod propagate;
pub(crate) mod reclaim;
pub(crate) mod write;
