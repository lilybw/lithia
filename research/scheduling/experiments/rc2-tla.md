<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# rc2-tla (H5 + H16, TLA+)

Branch `research/scheduling/rc2-tla`, tip `dd83131`, from `BASE` `876162f`; 2026-12-01. Two commits,
`a84f044` and `dd83131`, both confined to `docs/tla`. It had no README; this record comes from its
commit log and ADOPTION.md.

## Question

Can `Scheduling.tla` describe rc.2's engine, which always takes H5's one-step end and always cuts
off the walk below a solo source, without losing coverage (ADOPTION.md, decisions D2 and D3)?

## Change

- `a84f044` combined H5's TLA+ (`OneEnd`, `T_End`, thirteen `…End` twins) and H16's (`CutOff`,
  unframed solo writes, Case N re-framing, the value-based `NoGlitch`, eleven `MCCut…` models) in
  one `Scheduling.tla`. No count moved.
- `dd83131` set `OneEnd = TRUE` and `CutOff = TRUE` in every Scheduling model. The 21 old models
  keep their names and graphs, the thirteen `…End` twins were deleted, and the `MCCut…` models
  gained `OneEnd`.
- New models: `MCReflowSync` (D2), a synchronous node reflowed while its run is in flight; and
  `MCCreateFramed` and `MCCreatorFramed`, which add a `batches = WHOLE` node so that the writes are
  framed.

## Results

- Counts move, as the models now explore the engine's behaviour: `MCSupersede` 265 525 → 36 801
  states; `MCResilience` grows, 101 481 → 116 805.
- `MCSharedTarget`'s and `MCWhole`'s rows were dropped for `extended.yml` to record; `MCDiamond`
  stays bounded.
- Every TLA+ mutation in `docs/tla/README.md`'s tables fails one of the final models. `NoGlitch`'s
  value form was run beside its obligation form on the old models; that README records the result.
- Its engine is `BASE`'s, so on minas-tirith it measured within noise of the baseline everywhere.

## Verdict

Adopt: its `docs/tla` went into `verify/rc2` beside the [rc2](rc2.md) engine (8f645c9 there), where
the later fixes changed the spec further; PROTOCOL.md's index has no row for it. D3 asked for a twin of every model before the originals went;
this branch instead turned both constants on in the originals.

## Found on the way

- Removing `T_End`'s follow-up run fails `Terminates` on `MCReflowSync` (38 673 states), which no
  model caught before.
- Under `CutOff`, linking's entries and the one-step end's wake guard only framed regions, so their
  mutations no longer failed `MCCreate` or `MCCreator`; the two `…Framed` models catch them.
