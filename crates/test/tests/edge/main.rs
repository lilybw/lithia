// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! lithia's edge-case tests: one module per area, built as one test binary so it links once.

mod async_gen;
mod capture;
mod diagnostics;
mod keyed;
mod lifetime;
#[cfg(feature = "rc3")]
mod outputs;
mod ports;
mod propagation;
mod random;
mod runtime;
mod support;
mod values;
