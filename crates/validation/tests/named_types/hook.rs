// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The hidden hook a crate of lithia's ecosystem reads a named type by, used as linbo would: each `pub` subtle of a
//! view of handles shown by its path, its role and its handle, so a crate built on lithia reads a sub-graph into its
//! values, writes values back to its sources and subscribes to each subtle (spec §4.3).

use std::any::Any;

use lithia::__private::{SubtleRole, SubtleVisitor, Subtles};
use lithia::{Accessor, DerivedNode, Setter, SourceNode, Unsettable, node};
use tokio::sync::mpsc::UnboundedSender;

lithia::types!();

/// A named type with a `pub` sub-node of each role, a `pub` nested sub-graph and a private sub-node.
pub fn spot(start: u32) -> Spot {
    node!(
        pub x: u32 = start,
        pub doubled: u32 = |x| *x.get() * 2,
        pub size: node!(pub w: u8 = 3, pub h: u8 = 4),
        pub seen: x.accessor(),
        hidden: u32 = 9,
    )
}

/// Each subtle a visitor is shown: its path joined with `.`, its role, and which method showed it.
#[derive(Default)]
pub struct Listed(pub Vec<(String, SubtleRole, &'static str)>);

impl Listed {
    fn push(&mut self, path: &[&'static str], role: SubtleRole, kind: &'static str) {
        self.0.push((path.join("."), role, kind));
    }
}

impl SubtleVisitor for Listed {
    fn source<T: lithia::NodeValue>(&mut self, path: &[&'static str], role: SubtleRole, _: &SourceNode<T>) {
        self.push(path, role, "source");
    }

    fn derived<T: lithia::NodeValue>(&mut self, path: &[&'static str], role: SubtleRole, _: &DerivedNode<T>) {
        self.push(path, role, "derived");
    }

    fn accessor<T: lithia::NodeValue>(&mut self, path: &[&'static str], role: SubtleRole, _: &Accessor<T>) {
        self.push(path, role, "accessor");
    }

    fn setter<T: lithia::NodeValue>(&mut self, path: &[&'static str], role: SubtleRole, _: &Setter<T>) {
        self.push(path, role, "setter");
    }

    fn unsettable<T: lithia::NodeValue>(&mut self, path: &[&'static str], role: SubtleRole, _: &Unsettable<T>) {
        self.push(path, role, "unsettable");
    }
}

/// What a derive of linbo's would give a type's values: each field reached by its path, its value as `Any`.
pub trait Fields {
    /// Puts `value` in the field at `path`, where it is of that field's type.
    fn put(&mut self, path: &[&str], value: &dyn Any);
    /// Takes the value of the field at `path` out, for a source to be set to.
    fn take(&mut self, path: &[&str]) -> Option<Box<dyn Any>>;
}

impl Fields for SpotDto {
    fn put(&mut self, path: &[&str], value: &dyn Any) {
        let (u32s, u8s): (Option<&u32>, Option<&u8>) = (value.downcast_ref(), value.downcast_ref());
        match (path, u32s, u8s) {
            (["x"], Some(v), _) => self.x = *v,
            (["doubled"], Some(v), _) => self.doubled = *v,
            (["seen"], Some(v), _) => self.seen = *v,
            (["size", "w"], _, Some(v)) => self.size.w = *v,
            (["size", "h"], _, Some(v)) => self.size.h = *v,
            _ => {}
        }
    }

    fn take(&mut self, path: &[&str]) -> Option<Box<dyn Any>> {
        match path {
            ["x"] => Some(Box::new(self.x)),
            ["doubled"] => Some(Box::new(self.doubled)),
            ["seen"] => Some(Box::new(self.seen)),
            ["size", "w"] => Some(Box::new(self.size.w)),
            ["size", "h"] => Some(Box::new(self.size.h)),
            _ => None,
        }
    }
}

/// Reads each readable subtle's value into the values `D`.
pub struct Reader<'a, D: Fields>(pub &'a mut D);

impl<D: Fields> SubtleVisitor for Reader<'_, D> {
    fn source<T: lithia::NodeValue>(&mut self, path: &[&'static str], _: SubtleRole, node: &SourceNode<T>) {
        self.0.put(path, &*node.get());
    }

    fn derived<T: lithia::NodeValue>(&mut self, path: &[&'static str], _: SubtleRole, node: &DerivedNode<T>) {
        self.0.put(path, &*node.get());
    }

    fn accessor<T: lithia::NodeValue>(&mut self, path: &[&'static str], _: SubtleRole, node: &Accessor<T>) {
        self.0.put(path, &*node.get());
    }
}

/// Writes the values `D` hold back to the subtles that are sources, by the setter each view gives.
pub struct Writer<'a, D: Fields>(pub &'a mut D);

impl<D: Fields> SubtleVisitor for Writer<'_, D> {
    fn setter<T: lithia::NodeValue>(&mut self, path: &[&'static str], _: SubtleRole, node: &Setter<T>) {
        if let Some(Ok(value)) = self.0.take(path).map(|value: Box<dyn Any>| value.downcast::<T>()) {
            node.set(*value);
        }
    }
}

/// Subscribes to each readable subtle: a task per subtle sends its path whenever its value changes.
pub struct Subscriber(pub UnboundedSender<String>);

impl Subscriber {
    fn watch<T: lithia::NodeValue>(&self, path: &[&'static str], mut changes: lithia::Changes<T>) {
        let (sent, label): (UnboundedSender<String>, String) = (self.0.clone(), path.join("."));
        lithia::spawn(async move {
            while changes.next().await.is_some() {
                if sent.send(label.clone()).is_err() {
                    break;
                }
            }
        });
    }
}

impl SubtleVisitor for Subscriber {
    fn source<T: lithia::NodeValue>(&mut self, path: &[&'static str], _: SubtleRole, node: &SourceNode<T>) {
        self.watch(path, node.changes());
    }

    fn derived<T: lithia::NodeValue>(&mut self, path: &[&'static str], _: SubtleRole, node: &DerivedNode<T>) {
        self.watch(path, node.changes());
    }

    fn accessor<T: lithia::NodeValue>(&mut self, path: &[&'static str], _: SubtleRole, node: &Accessor<T>) {
        self.watch(path, node.changes());
    }
}

/// The paths `visit` shows of `view`, with their roles and the methods that showed them.
pub fn listed<V: Subtles>(view: &V) -> Vec<(String, SubtleRole, &'static str)> {
    let mut listed: Listed = Listed::default();
    view.visit_subtles(&mut listed);
    listed.0
}
