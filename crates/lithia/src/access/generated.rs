// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Written by .github/scripts/access.py from the outlines of the surfaces in this folder; do not edit.
// Included at the crate root, so that `$crate::__<crate>_access_<hash>` names each module.

/// What linbo reaches of lithia, named for a hash of its surface (spec §7.6, Access).
#[cfg(feature = "linbo-access")]
#[doc(hidden)]
pub mod __linbo_access_b025d7c6 {
    pub use crate::access::linbo::*;
}

/// Imports linbo's access module as `lithia_access` if `$hash` names its current surface; else fails to compile.
/// `lithia::__linbo_access!("b025d7c6");`
#[cfg(feature = "linbo-access")]
#[doc(hidden)]
#[macro_export]
macro_rules! __linbo_access {
    ("b025d7c6") => {
        use $crate::__linbo_access_b025d7c6 as lithia_access;
    };
    ($other:literal) => {
        compile_error!(concat!(
            "lithia's linbo access is now \"b025d7c6\", not ",
            stringify!($other),
            ": review what changed in lithia's src/access, then name the new hash"
        ));
    };
}

/// What lita reaches of lithia, named for a hash of its surface (spec §7.6, Access).
#[cfg(feature = "lita-access")]
#[doc(hidden)]
pub mod __lita_access_a9db1e1b {
    pub use crate::access::lita::*;
}

/// Imports lita's access module as `lithia_access` if `$hash` names its current surface; else fails to compile.
/// `lithia::__lita_access!("a9db1e1b");`
#[cfg(feature = "lita-access")]
#[doc(hidden)]
#[macro_export]
macro_rules! __lita_access {
    ("a9db1e1b") => {
        use $crate::__lita_access_a9db1e1b as lithia_access;
    };
    ($other:literal) => {
        compile_error!(concat!(
            "lithia's lita access is now \"a9db1e1b\", not ",
            stringify!($other),
            ": review what changed in lithia's src/access, then name the new hash"
        ));
    };
}
