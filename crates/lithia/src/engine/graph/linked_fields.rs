// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The fields of `node!(a: …, b: …)` that are nodes of their own, and fail with their host-node because their
//! `resilience` says so, as an output does (spec §3.7, §9.2). The host-node is no parent of theirs: it reruns none, and
//! neither keeps the other alive.

use std::sync::Arc;

use crate::Failure;
use crate::engine::graph::node::{AnyNode, NodeRef, WeakNodeRef};
use crate::engine::graph::parts::{NamedOutputs, OptionalPart, OutputsPart};
use crate::engine::sync::{Mutex, MutexGuard};

/// The fields linked to a host-node, by weak references.
pub(crate) struct FieldsFailingWithTheHost(Mutex<Vec<WeakNodeRef>>);

impl FieldsFailingWithTheHost {
    /// Links `field`, once however often its key finds it again, and lets go of those that were freed.
    fn link(&self, field: &NodeRef) {
        let mut fields: MutexGuard<'_, Vec<WeakNodeRef>> = self.0.lock();
        let is_another = |linked: &WeakNodeRef| -> bool {
            linked.strong_count() > 0 && !std::ptr::addr_eq(linked.as_ptr(), Arc::as_ptr(field))
        };
        fields.retain(is_another);
        fields.push(Arc::downgrade(field));
    }

    /// Fails each field as `host` fails now, or no more; returns them. Under the lock, so the last change is followed.
    fn follow(&self, host: &dyn AnyNode) -> Vec<NodeRef> {
        let linked: MutexGuard<'_, Vec<WeakNodeRef>> = self.0.lock();
        let failure: Option<Arc<Failure>> = host.failure_reaching_fields();
        let fields: Vec<NodeRef> = linked.iter().filter_map(WeakNodeRef::upgrade).collect();
        for field in fields.iter().filter(|field: &&NodeRef| !field.visible_state().is_ghost()) {
            match &failure {
                Some(failure) => field.visible_state().inherit(failure.clone()),
                None => field.visible_state().inherit_no_more(),
            }
        }
        // The lock goes first: a field held here alone by now is freed with it released.
        drop(linked);
        fields
    }
}

impl dyn AnyNode {
    /// Links `field`, a node of its own that fails with this one, and fails it as this one fails now, or no more; whether
    /// that may have changed its state.
    pub(crate) fn link_field(&self, field: &NodeRef) -> bool {
        let fields: &FieldsFailingWithTheHost =
            self.fields_failing_with_the_host().expect("lithia: a field linked to a node made without room for it");
        fields.link(field);
        // A field found again by its key may still fail as the host-node before this one did.
        let failed: bool = field.visible_state().inherits_a_failure();
        drop(fields.follow(self));
        failed || field.visible_state().inherits_a_failure()
    }

    /// Fails the linked fields as this node fails now, or no more; returns those alive, whose state may have changed.
    pub(crate) fn fields_follow_the_host(&self) -> Vec<NodeRef> {
        self.fields_failing_with_the_host()
            .map_or_else(Vec::new, |fields: &FieldsFailingWithTheHost| fields.follow(self))
    }
}

/// A host-node's outputs, `Outputs`, beside the fields that fail with it; only a `node!` that writes such a field makes one.
pub(crate) struct OutputsBesideLinkedFields<Outputs> {
    outputs: Outputs,
    fields: FieldsFailingWithTheHost,
}

impl<Outputs: OutputsPart> OptionalPart<NamedOutputs> for OutputsBesideLinkedFields<Outputs> {
    #[inline]
    fn is_present() -> bool {
        Outputs::is_present()
    }

    fn made(make: impl FnOnce() -> NamedOutputs) -> Self {
        let fields: FieldsFailingWithTheHost = FieldsFailingWithTheHost(Mutex::new(Vec::new()));
        OutputsBesideLinkedFields { outputs: Outputs::made(make), fields }
    }

    #[inline]
    fn get(&self) -> Option<&NamedOutputs> {
        self.outputs.get()
    }

    #[inline]
    fn get_mut(&mut self) -> Option<&mut NamedOutputs> {
        self.outputs.get_mut()
    }
}

impl<Outputs: OutputsPart> OutputsPart for OutputsBesideLinkedFields<Outputs> {
    fn fields_failing_with_the_host(&self) -> Option<&FieldsFailingWithTheHost> {
        Some(&self.fields)
    }
}
