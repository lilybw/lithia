// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The frame around every node made with a body: what it reads, its lookup by key, its creation and what it gives.

use proc_macro2::{Ident, TokenStream};
use quote::quote;

use lithia_parsing::hosted::OutputSpec;

use super::hosted::{out_token, out_tokens, output_policies, output_sub_graph};
use super::keyed::{KeyArg, looked_up_first, lookup_or_create};
use super::options::OptionChains;
use super::target::SubGraphTarget;

/// What runs a node's body.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum RunsBody {
    /// A derived node, as a parent changes.
    Derived,
    /// A source node's task, for an async block.
    InATask,
    /// The call that makes the source node, so that a keyed one's runs each time its maker does (spec §4.7).
    InTheCall,
}

/// A node made with a body, a source's block or a derived node's closure.
pub(super) struct Creation<'a> {
    /// The statics that say where the node is written.
    pub(super) site: &'a TokenStream,
    /// Binds a derived node's dependencies and checks them; empty for a source node.
    pub(super) dependencies: TokenStream,
    /// Binds the change detectors of what the body captures.
    pub(super) detectors: TokenStream,
    /// What runs its body, and when.
    pub(super) body: RunsBody,
    /// The outputs its body feeds, if it is a host-node.
    pub(super) outputs: Option<&'a [OutputSpec]>,
    /// Statements that end in the new node's handle.
    pub(super) create: TokenStream,
}

impl Creation<'_> {
    /// The whole expansion: a keyed node is looked up first, so that a reclaimed one with equal captures makes and clones
    /// nothing unless its body runs in the call, and either gives the handle or the sub-graph (spec §3.7, §4.7).
    pub(super) fn expand(self, key: Option<&KeyArg>, chains: &OptionChains, target: &SubGraphTarget) -> TokenStream {
        let lithia: TokenStream = crate::krate::lithia();
        let Creation { site, dependencies, detectors, body, outputs, create }: Creation<'_> = self;
        let specs: &[OutputSpec] = outputs.unwrap_or_default();
        let (looked_up, node): (TokenStream, TokenStream) = match key {
            None => (TokenStream::new(), create),
            Some(key) if body == RunsBody::InTheCall => {
                let found: TokenStream = looked_up_first(key, &chains.binding, &detectors, &output_shapes(specs));
                (TokenStream::new(), quote!(#found #create))
            }
            Some(key) => {
                let (value, lookup, bind): (TokenStream, TokenStream, &TokenStream) =
                    (key.value(), key.lookup(), &chains.binding);
                let shapes: TokenStream = output_shapes(specs);
                let (reclaim, handle): (TokenStream, TokenStream) = match body != RunsBody::Derived {
                    true => (
                        quote!(#lithia::__private::reclaim_source(#lookup, &__lithia_shape, #shapes, &__lithia_inputs)),
                        quote!(source),
                    ),
                    false => {
                        let reads: &TokenStream = &chains.reads;
                        let reclaim: TokenStream = quote! {
                            #lithia::__private::reclaim_derived(
                                #lookup, &__lithia_shape, #shapes, &__lithia_deps, &__lithia_inputs, #reads,
                            )
                        };
                        (reclaim, quote!(derived))
                    }
                };
                let bindings: TokenStream = quote!(let __lithia_key = #value; #bind #detectors);
                (bindings, lookup_or_create(reclaim, handle, &chains.reclaim, specs, create))
            }
        };
        let declared: TokenStream = match outputs {
            Some(outputs) => {
                let (tokens, policies): (TokenStream, TokenStream) = (out_tokens(outputs), output_policies(outputs));
                quote!(#tokens #policies)
            }
            None => TokenStream::new(),
        };
        let given: TokenStream = match outputs {
            Some(outputs) => {
                let sub_graph: TokenStream = output_sub_graph(outputs, body != RunsBody::Derived, target);
                quote!(let __lithia_host = { #node }; #sub_graph)
            }
            None => node,
        };
        quote! {{
            #site
            #dependencies
            #looked_up
            #declared
            #given
        }}
    }
}

/// What a lookup by key compares of `outputs`, their types and options (spec §10.1, Keyed nodes).
fn output_shapes(outputs: &[OutputSpec]) -> TokenStream {
    let shapes = outputs.iter().enumerate().map(|(index, _): (usize, &OutputSpec)| -> TokenStream {
        let token: Ident = out_token(index);
        quote!(#token.__lithia_shape(__lithia_output_policies[#index]))
    });
    quote!(&[#(#shapes),*])
}
