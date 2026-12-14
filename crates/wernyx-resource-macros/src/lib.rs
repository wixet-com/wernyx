//! Procedural macros of `wernyx-resource`. Use them through their re-exports in `wernyx_resource`, which
//! carry the documentation and the doctests.

use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::quote;

mod operation;
mod resource;

/// See `wernyx_resource::operation`.
#[proc_macro_attribute]
pub fn operation(args: TokenStream, item: TokenStream) -> TokenStream {
    let item = TokenStream2::from(item);
    match operation::expand(args.into(), item.clone()) {
        Ok(expanded) => expanded.into(),
        // The unchanged function is kept next to the error, so the error is the only one
        // reported (instead of follow-up errors about the missing function).
        Err(error) => {
            let error = error.into_compile_error();
            quote!(#error #item).into()
        }
    }
}

/// See `wernyx_resource::resource`.
#[proc_macro]
pub fn resource(input: TokenStream) -> TokenStream {
    match resource::expand(input.into()) {
        Ok(expanded) => expanded.into(),
        Err(error) => error.into_compile_error().into(),
    }
}
