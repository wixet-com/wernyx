//! `wx_api::keyset!`: a listing's sort, position and `PaginationSpec` from its sortable fields.

use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{format_ident, quote, quote_spanned};
use syn::{
    Attribute, Error, Ident, LitStr, Result, Token, Type, Visibility, braced,
    parse::{Parse, ParseStream},
    punctuated::Punctuated,
};

pub(crate) fn expand(input: TokenStream2) -> Result<TokenStream2> {
    let spec: Keyset = syn::parse2(input)?;
    Ok(spec.expand())
}

/// A sortable field of the row: its name and the type of its value.
struct Field {
    name: Ident,
    ty: Type,
}

impl Parse for Field {
    fn parse(input: ParseStream) -> Result<Self> {
        let name = input.parse()?;
        input.parse::<Token![:]>()?;
        Ok(Self {
            name,
            ty: input.parse()?,
        })
    }
}

struct Keyset {
    attrs: Vec<Attribute>,
    vis: Visibility,
    name: Ident,
    /// `name` without its `Pagination` suffix: `Product` for `ProductPagination`.
    prefix: String,
    row: Type,
    resource: LitStr,
    filters: Type,
    id: Type,
    sort: Vec<Field>,
}

const USAGE: &str = "expected `pub XPagination { row: X, resource: \"xs\", filters: XFilters, \
                     id: Uuid, sort: { field: Type, ... } }`";

impl Parse for Keyset {
    fn parse(input: ParseStream) -> Result<Self> {
        let attrs = input.call(Attribute::parse_outer)?;
        let vis = input.parse()?;
        let name: Ident = input.parse()?;
        let prefix = name
            .to_string()
            .strip_suffix("Pagination")
            .filter(|prefix| !prefix.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| {
                Error::new(
                    name.span(),
                    "name the specification `<Resource>Pagination` (`ProductPagination`): the \
                     generated sort, position and query are `ProductSort`, `ProductPosition` \
                     and `ProductListQuery`",
                )
            })?;
        let content;
        braced!(content in input);
        let (mut row, mut resource, mut filters, mut id, mut sort) = (None, None, None, None, None);
        while !content.is_empty() {
            let key: Ident = content.parse()?;
            content.parse::<Token![:]>()?;
            let duplicate = || Error::new(key.span(), format!("`{key}` is given twice"));
            match key.to_string().as_str() {
                "row" if row.is_none() => row = Some(content.parse::<Type>()?),
                "resource" if resource.is_none() => resource = Some(content.parse::<LitStr>()?),
                "filters" if filters.is_none() => filters = Some(content.parse::<Type>()?),
                "id" if id.is_none() => id = Some(content.parse::<Type>()?),
                "sort" if sort.is_none() => {
                    let fields;
                    braced!(fields in content);
                    sort = Some(Punctuated::<Field, Token![,]>::parse_terminated(&fields)?);
                }
                "row" | "resource" | "filters" | "id" | "sort" => return Err(duplicate()),
                _ => {
                    return Err(Error::new(
                        key.span(),
                        format!(
                            "unknown key `{key}`: a keyset takes `row`, `resource`, `filters`, \
                             `id` and `sort`"
                        ),
                    ));
                }
            }
            if !content.is_empty() {
                content.parse::<Token![,]>()?;
            }
        }
        let missing = |key: &str| Error::new(name.span(), format!("missing `{key}`; {USAGE}"));
        let resource = resource.ok_or_else(|| missing("resource"))?;
        if resource.value().is_empty() {
            return Err(Error::new(resource.span(), "`resource` cannot be empty"));
        }
        let sort: Vec<Field> = sort.map(|s| s.into_iter().collect()).unwrap_or_default();
        let mut seen: Vec<String> = Vec::new();
        for field in &sort {
            let field_name = field.name.to_string();
            if field_name == "id" {
                return Err(Error::new(
                    field.name.span(),
                    "`id` is always a sort (the default one) and the tiebreaker of the others; \
                     list only the other sortable fields",
                ));
            }
            if seen.contains(&field_name) {
                return Err(Error::new(
                    field.name.span(),
                    format!("`{field_name}` is listed twice"),
                ));
            }
            seen.push(field_name);
        }
        Ok(Self {
            attrs,
            vis,
            prefix,
            row: row.ok_or_else(|| missing("row"))?,
            resource,
            filters: filters.ok_or_else(|| missing("filters"))?,
            id: id.ok_or_else(|| missing("id"))?,
            sort,
            name,
        })
    }
}

/// `first_name` → `FirstName`.
fn pascal_case(name: &Ident) -> Ident {
    let text: String = name
        .to_string()
        .trim_start_matches("r#")
        .split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect::<String>())
                .unwrap_or_default()
        })
        .collect();
    Ident::new(&text, name.span())
}

impl Keyset {
    fn expand(&self) -> TokenStream2 {
        let Self {
            attrs,
            vis,
            name,
            prefix,
            row,
            resource,
            filters,
            id,
            sort,
        } = self;
        let sort_ty = format_ident!("{prefix}Sort", span = name.span());
        let position_ty = format_ident!("{prefix}Position", span = name.span());
        let query_ty = format_ident!("{prefix}ListQuery", span = name.span());
        let serde = quote!(::wx_api::__private::serde);
        let serde_crate = LitStr::new("::wx_api::__private::serde", Span::call_site());

        let field_names: Vec<LitStr> = sort
            .iter()
            .map(|field| LitStr::new(&field.name.to_string(), field.name.span()))
            .collect();
        let variants: Vec<Ident> = sort.iter().map(|field| pascal_case(&field.name)).collect();
        let types: Vec<&Type> = sort.iter().map(|field| &field.ty).collect();
        // The declared type is checked against the row's field where the value is copied, so a
        // missing field or a wrong type points at the field in the declaration.
        let values = sort.iter().map(|field| {
            let (name, ty) = (&field.name, &field.ty);
            quote_spanned!(name.span()=> <#ty as ::core::clone::Clone>::clone(&row.#name))
        });
        let id_value = quote!(<#id as ::core::clone::Clone>::clone(&row.id));

        let position_doc = " Where a page ends, in the order of its sort: the field's value and \
                            the id as tiebreaker. It travels in the signed cursor; generated by \
                            `wx_api::keyset!`.";
        let query_doc = format!(" The repository's query of a `{name}` listing.");

        // The sort has no doc comment: it would become its description in OpenAPI and in the
        // tool schemas, where the parameter that uses it already describes it.
        // `with_json_schema!` adds `JsonSchema` when wx-api has the `mcp` feature.
        quote! {
            ::wx_api::__private::with_json_schema! {
            #[derive(
                ::core::fmt::Debug,
                ::core::clone::Clone,
                ::core::marker::Copy,
                ::core::default::Default,
                ::core::cmp::PartialEq,
                ::core::cmp::Eq,
                ::core::hash::Hash,
                #serde::Serialize,
                #serde::Deserialize,
                utoipa::ToSchema,
            )]
            #[serde(crate = #serde_crate)]
            #vis enum #sort_ty {
                #[default]
                #[serde(rename = "id")]
                Id,
                #( #[serde(rename = #field_names)] #variants, )*
            }
            }

            #[doc = #position_doc]
            #[derive(
                ::core::fmt::Debug,
                ::core::clone::Clone,
                #serde::Serialize,
                #serde::Deserialize,
            )]
            #[serde(crate = #serde_crate, tag = "field", deny_unknown_fields)]
            #vis enum #position_ty {
                #[serde(rename = "id")]
                Id { id: #id },
                #( #[serde(rename = #field_names)] #variants { value: #types, id: #id }, )*
            }

            #(#attrs)*
            #[derive(::core::fmt::Debug, ::core::clone::Clone)]
            #vis struct #name;

            impl ::wx_api::pagination::PaginationSpec for #name {
                type Row = #row;
                type Sort = #sort_ty;
                type Filters = #filters;
                type Position = #position_ty;

                const RESOURCE: &'static str = #resource;

                fn position(row: &#row, sort: &#sort_ty) -> #position_ty {
                    match sort {
                        #sort_ty::Id => #position_ty::Id { id: #id_value },
                        #( #sort_ty::#variants => #position_ty::#variants {
                            value: #values,
                            id: #id_value,
                        }, )*
                    }
                }

                fn position_matches(position: &#position_ty, sort: &#sort_ty) -> bool {
                    ::core::matches!(
                        (position, sort),
                        (#position_ty::Id { .. }, #sort_ty::Id)
                        #( | (#position_ty::#variants { .. }, #sort_ty::#variants) )*
                    )
                }
            }

            #[doc = #query_doc]
            #vis type #query_ty = ::wx_api::pagination::PageQuery<#name>;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expanded(input: TokenStream2) -> String {
        expand(input).unwrap().to_string()
    }

    fn error(input: TokenStream2) -> String {
        expand(input).unwrap_err().to_string()
    }

    #[test]
    fn generates_sort_position_and_specification_from_the_fields() {
        let output = expanded(quote! {
            pub UserPagination {
                row: UserRecord,
                resource: "users",
                filters: UserFilters,
                id: Uuid,
                sort: { first_name: String, last_name: String },
            }
        });
        for expected in [
            "pub enum UserSort",
            "# [default] # [serde (rename = \"id\")] Id",
            "# [serde (rename = \"first_name\")] FirstName",
            "pub enum UserPosition",
            "FirstName { value : String , id : Uuid }",
            "pub struct UserPagination",
            "const RESOURCE : & 'static str = \"users\"",
            "type Filters = UserFilters",
            "pub type UserListQuery = :: wx_api :: pagination :: PageQuery < UserPagination >",
            "(UserPosition :: LastName { .. } , UserSort :: LastName)",
        ] {
            assert!(
                output.contains(expected),
                "missing `{expected}` in {output}"
            );
        }
    }

    #[test]
    fn only_id_is_a_listing_without_sort_fields() {
        let output = expanded(quote! {
            NotePagination { row: Note, resource: "notes", filters: NoFilters, id: Uuid }
        });
        assert!(output.contains("enum NoteSort { # [default] # [serde (rename = \"id\")] Id , }"));
    }

    #[test]
    fn misuse_explains_the_fix() {
        for (input, message) in [
            (
                quote!(Products {
                    row: P,
                    resource: "p",
                    filters: F,
                    id: Uuid
                }),
                "name the specification `<Resource>Pagination`",
            ),
            (
                quote!(PPagination {
                    row: P,
                    filters: F,
                    id: Uuid
                }),
                "missing `resource`",
            ),
            (
                quote!(PPagination { row: P, resource: "p", filters: F, id: Uuid, sort: { id: Uuid } }),
                "`id` is always a sort",
            ),
            (
                quote!(PPagination { row: P, resource: "p", filters: F, id: Uuid, sort: { a: String, a: String } }),
                "`a` is listed twice",
            ),
            (
                quote!(PPagination {
                    row: P,
                    resource: "p",
                    filters: F,
                    id: Uuid,
                    order: {}
                }),
                "unknown key `order`",
            ),
            (
                quote!(PPagination {
                    row: P,
                    row: P,
                    resource: "p",
                    filters: F,
                    id: Uuid
                }),
                "`row` is given twice",
            ),
            (
                quote!(PPagination {
                    row: P,
                    resource: "",
                    filters: F,
                    id: Uuid
                }),
                "`resource` cannot be empty",
            ),
        ] {
            let error = error(input);
            assert!(error.contains(message), "`{message}` not in `{error}`");
        }
    }

    #[test]
    fn variants_are_the_fields_in_pascal_case() {
        let ident = Ident::new("created_at", Span::call_site());
        assert_eq!(pascal_case(&ident).to_string(), "CreatedAt");
    }
}
