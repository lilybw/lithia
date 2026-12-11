// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Written by .github/scripts/access.py from the outlines of the surfaces in this folder; do not edit.
// Included at the crate root, so that `$crate::__<crate>_access_<hash>` names each module.

/// What lithion reaches of lithia, named for a hash of its surface (spec §7.6, Access).
#[cfg(feature = "lithion-access")]
#[doc(hidden)]
pub mod __lithion_access_1333599d {
    pub use crate::access::lithion::*;
}

/// Imports lithion's access module as `lithia_access` if `$hash` names its current surface; else fails to compile.
/// `lithia::__lithion_access!("1333599d");`
#[cfg(feature = "lithion-access")]
#[doc(hidden)]
#[macro_export]
macro_rules! __lithion_access {
    ("1333599d") => {
        use $crate::__lithion_access_1333599d as lithia_access;
    };
    ($other:literal) => {
        compile_error!(concat!(
            "lithia's lithion access is now \"1333599d\", not ",
            stringify!($other),
            ": review what changed in lithia's src/access, then name the new hash"
        ));
    };
}
