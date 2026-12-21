// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Written by .github/scripts/access.py from the outlines of the surfaces in this folder; do not edit.
// Included at the crate root, so that `$crate::__<crate>_access_<hash>` names each module.

/// What linbo reaches of lithia, named for a hash of its surface (spec §7.6, Access).
#[cfg(feature = "linbo-access")]
#[doc(hidden)]
pub mod __linbo_access_f7dbae09 {
    pub use crate::access::linbo::*;
}

/// Imports linbo's access module as `lithia_access` if `$hash` names its current surface; else fails to compile.
/// `lithia::__linbo_access!("f7dbae09");`
#[cfg(feature = "linbo-access")]
#[doc(hidden)]
#[macro_export]
macro_rules! __linbo_access {
    ("f7dbae09") => {
        use $crate::__linbo_access_f7dbae09 as lithia_access;
    };
    ($other:literal) => {
        compile_error!(concat!(
            "lithia's linbo access is now \"f7dbae09\", not ",
            stringify!($other),
            ": review what changed in lithia's src/access, then name the new hash"
        ));
    };
}

/// What lita reaches of lithia, named for a hash of its surface (spec §7.6, Access).
#[cfg(feature = "lita-access")]
#[doc(hidden)]
pub mod __lita_access_3ea31c80 {
    pub use crate::access::lita::*;
}

/// Imports lita's access module as `lithia_access` if `$hash` names its current surface; else fails to compile.
/// `lithia::__lita_access!("3ea31c80");`
#[cfg(feature = "lita-access")]
#[doc(hidden)]
#[macro_export]
macro_rules! __lita_access {
    ("3ea31c80") => {
        use $crate::__lita_access_3ea31c80 as lithia_access;
    };
    ($other:literal) => {
        compile_error!(concat!(
            "lithia's lita access is now \"3ea31c80\", not ",
            stringify!($other),
            ": review what changed in lithia's src/access, then name the new hash"
        ));
    };
}
