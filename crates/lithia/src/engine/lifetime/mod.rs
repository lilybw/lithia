// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! How long nodes live: operations, support, disposal and teardown, and deferred drops (spec §10).

pub(crate) mod constant;
pub(crate) mod dispose;
pub(crate) mod drops;
pub(crate) mod ending;
pub(crate) mod handles;
pub(crate) mod last_item;
pub(crate) mod op;
pub(crate) mod support;
pub(crate) mod teardown;
