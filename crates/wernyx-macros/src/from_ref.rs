//! `#[derive(wernyx::FromRef)]`: a router state lends each field to the handlers, also when it
//! is generic.

use proc_macro2::TokenStream as TokenStream2;
use quote::{ToTokens, quote_spanned};
use syn::{Data, DeriveInput, Error, Fields, Result, parse_quote, spanned::Spanned};

pub(crate) fn expand(input: TokenStream2) -> Result<TokenStream2> {
    let input: DeriveInput = syn::parse2(input)?;
    let not_supported = || {
        Error::new_spanned(
            &input.ident,
            "`#[derive(wernyx::FromRef)]` supports structs with named fields: one field per \
             value the handlers extract (use cases, `AuthService`, ...)",
        )
    };
    let Data::Struct(data) = &input.data else {
        return Err(not_supported());
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(not_supported());
    };
    let state = &input.ident;
    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();
    let mut seen: Vec<(String, &syn::Field)> = Vec::new();
    let mut impls = TokenStream2::new();
    for field in &fields.named {
        if skipped(field)? {
            continue;
        }
        let ty = &field.ty;
        let key = ty.to_token_stream().to_string();
        if let Some((_, first)) = seen.iter().find(|(seen, _)| *seen == key) {
            let mut error = Error::new_spanned(
                ty,
                format!(
                    "two fields have the type `{key}`, so a handler could not tell which one it \
                     extracts; mark one with `#[from_ref(skip)]` or give them different types"
                ),
            );
            error.combine(Error::new_spanned(&first.ty, "first field of that type"));
            return Err(error);
        }
        seen.push((key, field));
        let name = field.ident.as_ref().expect("named field");
        let mut where_clause = where_clause.cloned().unwrap_or_else(|| parse_quote!(where));
        where_clause
            .predicates
            .push(parse_quote!(#ty: ::core::clone::Clone));
        impls.extend(quote_spanned! {ty.span()=>
            impl #impl_generics ::wernyx::axum::extract::FromRef<#state #type_generics> for #ty
            #where_clause
            {
                fn from_ref(state: &#state #type_generics) -> Self {
                    ::core::clone::Clone::clone(&state.#name)
                }
            }
        });
    }
    Ok(impls)
}

/// Whether the field has `#[from_ref(skip)]`, the only option.
fn skipped(field: &syn::Field) -> Result<bool> {
    let mut skip = false;
    for attr in field.attrs.iter().filter(|a| a.path().is_ident("from_ref")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("skip") {
                skip = true;
                Ok(())
            } else {
                Err(meta.error("the only option is `#[from_ref(skip)]`"))
            }
        })?;
    }
    Ok(skip)
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::*;

    #[test]
    fn each_field_is_lent_with_the_states_generics() {
        let output = expand(quote! {
            struct ProductsState<R> where R: Send {
                use_cases: UseCases<R>,
                #[from_ref(skip)]
                signer: CursorSigner,
                auth: AuthService<AppUser>,
            }
        })
        .unwrap()
        .to_string();
        assert!(output.contains(
            "impl < R > :: wernyx :: axum :: extract :: FromRef < ProductsState < R > > for UseCases < R > where R : Send , UseCases < R > : :: core :: clone :: Clone"
        ), "{output}");
        assert!(output.contains("for AuthService < AppUser >"), "{output}");
        assert!(
            output.contains("Clone :: clone (& state . auth)"),
            "{output}"
        );
        assert!(!output.contains("CursorSigner"), "{output}");
    }

    #[test]
    fn misuse_explains_the_fix() {
        for (input, message) in [
            (
                quote!(
                    struct S(u8);
                ),
                "structs with named fields",
            ),
            (
                quote!(
                    enum S {
                        A,
                    }
                ),
                "structs with named fields",
            ),
            (
                quote!(
                    struct S {
                        a: Crud<R>,
                        b: Crud<R>,
                    }
                ),
                "two fields have the type `Crud < R >`",
            ),
            (
                quote!(
                    struct S {
                        #[from_ref(rename = "x")]
                        a: A,
                    }
                ),
                "the only option is `#[from_ref(skip)]`",
            ),
        ] {
            let error = expand(input).unwrap_err().to_string();
            assert!(error.contains(message), "`{message}` not in `{error}`");
        }
    }
}
