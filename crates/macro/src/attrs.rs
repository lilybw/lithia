// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `#[lithia::main]` and `#[lithia::test]`: tokio's attribute, as given, on a function whose body runs
//! as a lithia task (spec §3.5).

use proc_macro2::{Delimiter, Spacing, Span, TokenStream, TokenTree};
use quote::{ToTokens, quote, quote_spanned};
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::{Attribute, Ident, ItemFn, Meta, Token};

/// The two attributes, by the name each shares with tokio's.
#[derive(Clone, Copy)]
pub(crate) enum Entry {
    Main,
    Test,
}

impl Entry {
    fn name(self) -> &'static str {
        match self {
            Entry::Main => "main",
            Entry::Test => "test",
        }
    }
}

/// tokio's arguments that, written alone, are read as arguments rather than as an attribute's path.
const BARE_ARGUMENTS: &[&str] = &["flavor", "worker_threads", "start_paused"];

/// Expands an attribute. On an error in its arguments the function still runs under tokio's attribute,
/// and on one in the function it is emitted as written, so it exists for the IDE and the crate.
pub(crate) fn expand(entry: Entry, args: TokenStream, item: TokenStream) -> TokenStream {
    let mut errors: Option<syn::Error> = None;
    let attribute: Meta = runtime_attribute(entry, args).unwrap_or_else(|error: syn::Error| {
        combine(&mut errors, error);
        default_attribute(entry)
    });
    let mut tokens: TokenStream = match syn::parse2::<ItemFn>(item.clone()).and_then(|function: ItemFn| {
        check(entry, &function)?;
        Ok(function)
    }) {
        Ok(function) => wrapped(entry, &attribute, &function),
        Err(error) => {
            combine(&mut errors, error);
            item
        }
    };
    if let Some(errors) = errors {
        let mut reported: TokenStream = errors.to_compile_error();
        reported.extend(tokens);
        tokens = reported;
    }
    tokens
}

/// tokio's attribute through lithia's own dependency, for an attribute given none, so the user's crate
/// need not depend on tokio; a test runs threaded, as lithia's tests do unless they say otherwise.
fn default_attribute(entry: Entry) -> Meta {
    match entry {
        Entry::Main => syn::parse_quote!(::lithia::__private::tokio::main(crate = "::lithia::__private::tokio")),
        Entry::Test => syn::parse_quote!(::lithia::__private::tokio::test(
            crate = "::lithia::__private::tokio",
            flavor = "multi_thread"
        )),
    }
}

/// The attribute that starts the runtime: the one given, as written, or tokio's.
fn runtime_attribute(entry: Entry, args: TokenStream) -> syn::Result<Meta> {
    if args.is_empty() {
        return Ok(default_attribute(entry));
    }
    let name: &str = entry.name();
    let expected: String = format!(
        "`#[lithia::{name}]` takes one attribute that starts a tokio runtime, as `tokio::{name}` or \
         `tokio::{name}(flavor = \"current_thread\")`"
    );
    let Ok(metas) = Punctuated::<Meta, Token![,]>::parse_terminated.parse2(args.clone()) else {
        return Err(syn::Error::new_spanned(args, expected));
    };
    // tokio's arguments written as lithia's own go in tokio's attribute.
    if metas.iter().all(is_argument) {
        let message: String = format!(
            "`#[lithia::{name}]` takes tokio's attribute, arguments and all: write `#[lithia::{name}(tokio::{name}({}))]`",
            spelled(args.clone())
        );
        return Err(syn::Error::new_spanned(args, message));
    }
    match metas.into_iter().collect::<Vec<Meta>>().as_slice() {
        [attribute @ (Meta::Path(_) | Meta::List(_))] => Ok(attribute.clone()),
        _ => Err(syn::Error::new_spanned(args, expected)),
    }
}

/// Whether `meta` reads as an argument, `name = value` or a bare argument's name, not as an attribute.
fn is_argument(meta: &Meta) -> bool {
    match meta {
        Meta::NameValue(pair) => pair.path.get_ident().is_some(),
        Meta::Path(path) => {
            path.get_ident().is_some_and(|ident: &Ident| BARE_ARGUMENTS.iter().any(|name: &&str| ident == name))
        }
        Meta::List(_) => false,
    }
}

/// Refuses a function lithia cannot run: one not `async`, or one beside tokio's attribute, above or below.
fn check(entry: Entry, function: &ItemFn) -> syn::Result<()> {
    let name: &str = entry.name();
    let beside: String = format!("`#[lithia::{name}]` takes tokio's attribute inside it, not beside it: write");
    if let Some(tokio) = function.attrs.iter().find(|attribute: &&Attribute| is_tokio_entry(attribute)) {
        let message: String = format!("{beside} `#[lithia::{name}({})]`", spelled(tokio.meta.to_token_stream()));
        return Err(syn::Error::new_spanned(tokio, message));
    }
    if function.sig.asyncness.is_some() {
        return Ok(());
    }
    // tokio's attribute above lithia's has already made the function a plain one that blocks on its body.
    let message: String = if is_tokio_expansion(function.block.to_token_stream()) {
        format!("{beside} `#[lithia::{name}(tokio::{name}(…))]` in place of both")
    } else {
        format!("#[lithia::{name}] needs an `async fn`; the async keyword is missing")
    };
    Err(syn::Error::new_spanned(function.sig.fn_token, message))
}

/// Whether an attribute is tokio's `main` or `test`, by any path through a crate or module named `tokio`.
fn is_tokio_entry(attribute: &Attribute) -> bool {
    let segments: Vec<String> =
        attribute.path().segments.iter().map(|segment: &syn::PathSegment| segment.ident.to_string()).collect();
    segments.len() > 1
        && segments.iter().any(|segment: &String| segment == "tokio")
        && segments.last().is_some_and(|last: &String| last == "main" || last == "test")
}

/// Whether tokens build a runtime and block on a future, as tokio's attribute expands to.
fn is_tokio_expansion(tokens: TokenStream) -> bool {
    /// Notes whether `enable_all` and `block_on` occur in `tokens`, at any depth.
    fn scan(tokens: TokenStream, found: &mut (bool, bool)) {
        for tree in tokens {
            match tree {
                TokenTree::Ident(ident) => {
                    found.0 |= ident == "enable_all";
                    found.1 |= ident == "block_on";
                }
                TokenTree::Group(group) => scan(group.stream(), found),
                TokenTree::Punct(_) | TokenTree::Literal(_) => {}
            }
        }
    }
    let mut found: (bool, bool) = (false, false);
    scan(tokens, &mut found);
    found == (true, true)
}

/// The function under `attribute`, its body run as a lithia task.
fn wrapped(entry: Entry, attribute: &Meta, function: &ItemFn) -> TokenStream {
    let body: &syn::Block = &function.block;
    // tokio points the runtime's code at the body's last statement, which the user's braces stand for.
    let span: Span = body.brace_token.span.join();
    let run: TokenStream = match entry {
        Entry::Main => quote_spanned!(span=> ::lithia::__private::entry(async move #body).await),
        Entry::Test => {
            let name: String = function.sig.ident.to_string();
            quote_spanned!(span=> ::lithia::__private::entry_test(#name, async move #body).await)
        }
    };
    let attrs: &[Attribute] = &function.attrs;
    let vis: &syn::Visibility = &function.vis;
    let sig: &syn::Signature = &function.sig;
    let paused: TokenStream = start_paused(attribute);
    quote! {
        #paused
        #[#attribute]
        #(#attrs)*
        #vis #sig {
            #run
        }
    }
}

/// Where tokio's attribute pauses the clock, brings in the stand-in that names lithia's `test-util`
/// feature should tokio's be off; tokio's own method takes precedence over it.
fn start_paused(attribute: &Meta) -> TokenStream {
    let Meta::List(list) = attribute else { return TokenStream::new() };
    let pauses: bool = list
        .tokens
        .clone()
        .into_iter()
        .any(|tree: TokenTree| matches!(&tree, TokenTree::Ident(ident) if ident == "start_paused"));
    if !pauses {
        return TokenStream::new();
    }
    quote! {
        #[allow(unused_imports)]
        use ::lithia::__private::StartPaused as _;
    }
}

/// Tokens as source spells them: no spaces inside a path, one after a comma and around a binary operator.
fn spelled(tokens: TokenStream) -> String {
    let mut text: String = String::new();
    // Whether the last token ends an operand, so an operator after it is binary; the punctuation read so far.
    let mut word: bool = false;
    let mut punct: String = String::new();
    for tree in tokens {
        if let TokenTree::Punct(next) = &tree {
            punct.push(next.as_char());
            if next.spacing() == Spacing::Joint {
                continue;
            }
        }
        if !punct.is_empty() {
            match punct.as_str() {
                "::" | "." | "#" => text += &punct,
                "," | ";" => text += &format!("{punct} "),
                _ if word => text += &format!(" {punct} "),
                _ => text += &punct,
            }
            punct.clear();
            word = false;
        }
        match &tree {
            TokenTree::Punct(_) => {}
            TokenTree::Ident(_) | TokenTree::Literal(_) => {
                if word {
                    text.push(' ');
                }
                text += &tree.to_string();
                word = true;
            }
            TokenTree::Group(group) => {
                let (open, close): (&str, &str) = match group.delimiter() {
                    Delimiter::Parenthesis => ("(", ")"),
                    Delimiter::Bracket => ("[", "]"),
                    Delimiter::Brace => (if word { " { " } else { "{ " }, " }"),
                    Delimiter::None => ("", ""),
                };
                text += &format!("{open}{}{close}", spelled(group.stream()));
                word = true;
            }
        }
    }
    text += &punct;
    text.trim_end().trim_end_matches(',').to_owned()
}

/// Adds `error` to those found so far, so every error is reported at once.
fn combine(errors: &mut Option<syn::Error>, error: syn::Error) {
    match errors {
        Some(errors) => errors.combine(error),
        None => *errors = Some(error),
    }
}

#[cfg(test)]
mod tests {
    use super::Entry;

    /// Each attribute's expansion, given no attribute, tokio's with arguments, one that pauses the clock
    /// and one through a re-export, in `snapshots/` beside its input.
    const CASES: &[(&str, Entry, &str, &str)] = &[
        ("attr_main", Entry::Main, "", "async fn main() { let n: SourceNode<u32> = node!(0); }"),
        (
            "attr_main_tokio",
            Entry::Main,
            "tokio::main(flavor = \"current_thread\", name = \"app\")",
            "/// Runs the app.\nasync fn main() -> Result<(), String> { lithia::flush().await; Ok(()) }",
        ),
        ("attr_test", Entry::Test, "", "async fn counts() { lithia::flush().await; }"),
        ("attr_test_paused", Entry::Test, "tokio::test(start_paused = true)", "#[ignore]\nasync fn paused() {}"),
        ("attr_test_re_export", Entry::Test, "rt::test(flavor = \"multi_thread\")", "async fn counts() {}"),
    ];

    #[test]
    fn expansions_match_their_snapshots() {
        let overwrite: bool = std::env::var("LITHIA_SNAPSHOTS").is_ok_and(|mode: String| mode == "overwrite");
        let mut stale: Vec<&str> = Vec::new();
        for (name, entry, args, item) in CASES {
            let tokens: proc_macro2::TokenStream = super::expand(
                *entry,
                args.parse().expect("the arguments lex"),
                item.parse().expect("the function lexes"),
            );
            let expansion: String = prettyplease::unparse(&syn::parse2(tokens).expect("the expansion is items"));
            let input: String =
                format!("// #[lithia::{}({args})]\n// {}\n\n", entry.name(), item.replace('\n', "\n// "));
            if !crate::tests::snapshots::matches(name, &format!("{input}{expansion}"), overwrite) {
                stale.push(name);
            }
        }
        assert!(stale.is_empty(), "expansions changed: {stale:?}; review them, then LITHIA_SNAPSHOTS=overwrite");
    }

    #[test]
    fn arguments_are_spelled_as_source_writes_them() {
        let spelled = |text: &str| -> String { super::spelled(text.parse().expect("the tokens lex")) };
        assert_eq!(
            spelled("flavor = \"current_thread\", start_paused = true,"),
            "flavor = \"current_thread\", start_paused = true"
        );
        assert_eq!(spelled("::my::tokio::main(worker_threads = n + 1)"), "::my::tokio::main(worker_threads = n + 1)");
        assert_eq!(spelled("a == -b"), "a == -b");
    }
}
