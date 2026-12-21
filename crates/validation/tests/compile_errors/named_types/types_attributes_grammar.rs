// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `types!(…)` takes a visibility, then groups of attributes, each after a comma and labelled by a view or by none: a
// label that names no view, one that labels no attribute, one after attributes with no comma between and attributes
// after a visibility with no comma between are refused, each at itself, and so is input that is no attribute (spec
// §4.3, §4.6).
mod unknown {
    lithia::types!(Values: #[derive(Debug)]);
}

mod empty {
    lithia::types!(#[doc(hidden)], Dto:);
}

mod no_comma {
    lithia::types!(#[doc(hidden)] Dto: #[derive(Debug)]);
}

mod no_attribute {
    lithia::types!(Dto: #[derive(Debug)], derive(Debug));
}

mod visibility_no_comma {
    lithia::types!(pub(crate) #[doc(hidden)]);
}

mod visibility_later {
    lithia::types!(#[doc(hidden)], pub(crate));
}

fn main() {}
