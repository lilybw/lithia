// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Written by .github/scripts/access.py from the outlines of the surfaces in this folder; do not edit.
// Included at the crate root, so that `$crate::__<crate>_access_<hash>` names each module.

/// What lithion reaches of lithia, named for a hash of its surface (spec §7.6, Access).
#[cfg(feature = "lithion-access")]
#[doc(hidden)]
pub mod __lithion_access_7aab4fe8 {
    pub use crate::access::lithion::*;
}

/// Imports lithion's access module as `lithia_access` if `$hash` names its current surface; else fails to compile.
/// `lithia::__lithion_access!("7aab4fe8");`
#[cfg(feature = "lithion-access")]
#[doc(hidden)]
#[macro_export]
macro_rules! __lithion_access {
    ("7aab4fe8") => {
        use $crate::__lithion_access_7aab4fe8 as lithia_access;
    };
    ($other:literal) => {
        compile_error!(concat!(
            "lithia's lithion access is now \"7aab4fe8\", not ",
            stringify!($other),
            ": review what changed in lithia's src/access, then name the new hash"
        ));
    };
}
