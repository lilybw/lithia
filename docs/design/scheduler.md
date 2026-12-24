<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# How a write and two awaits move through the scheduler

Status: describes the engine as of 1.0.0-rc.4; the spec is the reference where they differ.

A comic in three acts follows a small app through lithia's scheduler: a local user that starts as Guest, a lookup
in a local database that logs the real user in, and a remote fetch of that user's data. It shows the steps the
spec describes in §7 (propagation), §8 (pending and async), §11.3 and §11.4 (where runs are polled), and what
readers see of each node's value and state along the way (§3.4, flicker suppression in §7.6).

```rust
let region = node!(Region::Eu);
let user = node!(current_user, { init: User::guest() }); // async fn current_user() -> User
let profile = node!(|user, region| fetch_profile(user.get().id, *region.get())); // its future makes it async
let screen = node!(|user, profile, profile.node.state() as loading| greet(/* … */));
lithia::flush().await;
```

![The scheduler comic](scheduler/strip.svg)

- Act 1, startup: the nodes are created in one poll, `flush()` delivers the batch and seeds a propagation window whose framing
  reaches every node below it, `user`'s and `profile`'s runs each get a task of their own and suspend, and `screen`
  shows what is known. The propagation window settles and `flush()` returns while both awaits are open.
- Act 2, the database answers: `user` publishes Lily in a child window, the fetch for Guest is superseded, and its
  replacement suspends while `screen` reruns.
- Act 3, the fetch completes: `profile` publishes in a child window, `screen`'s entries coalesce into one run, and
  `lithia::testing::settled` returns.

Each panel names its propagation window; the lanes under each act show which task polled what, and where each run waits. The band
at the bottom gives the rules for where a ready run is polled, and where `equals`, `batches`, `resilience` and
`disposed` act in this story. Every caption's spec sections are cited beside it in the generator.

The panels are also kept one per file in [scheduler/](scheduler/), for slides and the site. The comic picks one
interleaving of the two awaits and draws one lane per task rather than per worker thread; other interleavings give
the same values and states.

To change it, edit `.github/scripts/scheduler_comic.py` and run
`python3 .github/scripts/scheduler_comic.py docs/design/scheduler`. Colours follow the reader's light or dark setting.
