//! Procedural macros of wx-api.
//!
//! Applications use them through their re-exports in `wx_api` (`#[wx_api::dto]`,
//! `#[wx_api::endpoint]`, `wx_api::keyset!`, `#[derive(wx_api::FromRef)]`), which carry the documentation. This crate has no stable API of its
//! own.

use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::quote;

mod dto;
mod endpoint;
mod from_ref;
mod keyset;
mod tokens;

/// See `wx_api::dto`.
#[proc_macro_attribute]
pub fn dto(args: TokenStream, item: TokenStream) -> TokenStream {
    expand_or_report(dto::expand, args, item)
}

/// See `wx_api::endpoint`.
#[proc_macro_attribute]
pub fn endpoint(args: TokenStream, item: TokenStream) -> TokenStream {
    expand_or_report(endpoint::expand, args, item)
}

/// See `wx_api::FromRef`.
#[proc_macro_derive(FromRef, attributes(from_ref))]
pub fn derive_from_ref(input: TokenStream) -> TokenStream {
    match from_ref::expand(input.into()) {
        Ok(expanded) => expanded.into(),
        Err(error) => error.into_compile_error().into(),
    }
}

/// See `wx_api::keyset`.
#[proc_macro]
pub fn keyset(input: TokenStream) -> TokenStream {
    match keyset::expand(input.into()) {
        Ok(expanded) => expanded.into(),
        Err(error) => error.into_compile_error().into(),
    }
}

/// On error, the unchanged item is kept next to it, so the error is the only one reported
/// (instead of follow-up errors about the missing item and unused imports).
fn expand_or_report(
    expand: fn(TokenStream2, TokenStream2) -> syn::Result<TokenStream2>,
    args: TokenStream,
    item: TokenStream,
) -> TokenStream {
    let item = TokenStream2::from(item);
    match expand(args.into(), item.clone()) {
        Ok(expanded) => expanded.into(),
        Err(error) => {
            let error = error.into_compile_error();
            quote!(#error #item).into()
        }
    }
}
