// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CM (spec §13): what a crate that renames lithia-core builds runs as lithia does, its entry attributes
//! included, and its sites are named, not placed (spec §4.3).

use lithia_renamed::{Count, Pos, PosDto, count, forms, make, rect};
use reactive::{SourceHandle, node};

#[reactive::test]
async fn a_renamed_lithia_builds_and_names_every_form() {
    let pos: Pos = make(4);
    reactive::flush().await;
    assert_eq!((*pos.x.get(), *pos.doubled.get(), *pos.size.w.get()), (4, 8, 3));
    let site: &reactive::Site = pos.node.site();
    assert_eq!((site.name, site.path, site.is_positional()), ("Pos", "lithia_renamed::make@pos", false));
    assert_eq!(<Pos as reactive::SubGraphType>::PATH, "lithia_renamed::make@pos");
    let count: Count = count(5);
    assert_eq!((*count.get(), count.node.site().name), (5, "Count"));
    assert_eq!(rect(), ("RectRect", "lithia_renamed::rect@rect"));
    let input: SourceHandle<u32> = node!(42u32);
    let (low, keyed, awaited) = forms(&input);
    reactive::flush().await;
    assert_eq!((*low.get(), *keyed.get()), (2, 294));
    input.set(51);
    reactive::flush().await;
    assert_eq!((*low.get(), *keyed.get(), *awaited.get()), (1, 357, 52));
    let dto: PosDto = PosDto { x: 1, doubled: 2, size: lithia_renamed::pos::SizeDto { w: 3 } };
    assert_eq!(dto.size.w, 3);
}

#[reactive::test(tokio::test(flavor = "current_thread"))]
async fn tokios_attribute_given_by_name_runs_too() {
    let pos: Pos = make(1);
    pos.x.set(2);
    reactive::flush().await;
    assert_eq!(*pos.doubled.get(), 4);
}
