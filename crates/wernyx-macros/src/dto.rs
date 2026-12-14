//! `#[wernyx::dto]`: OpenAPI constraints and defaults derived from `#[validate]` and `#[serde]`,
//! and the non-nullable schema of a change's fields (`trim_some`, `trim_multiline_some`,
//! `non_null`).

use proc_macro2::{Span, TokenStream as TokenStream2, TokenTree};
use quote::{ToTokens, format_ident, quote, quote_spanned};
use syn::{
    Attribute, Data, DeriveInput, Error, ExprPath, Field, Fields, GenericArgument, Lit, LitStr,
    Meta, Path, PathArguments, Result, Token, Type, meta::ParseNestedMeta, parse_quote,
    punctuated::Punctuated,
};

use crate::tokens::{skip_value, top_level_keys};

pub(crate) fn expand(args: TokenStream2, item: TokenStream2) -> Result<TokenStream2> {
    if !args.is_empty() {
        return Err(Error::new_spanned(
            args,
            "`#[wernyx::dto]` takes no arguments",
        ));
    }
    let mut input: DeriveInput = syn::parse2(item)?;
    let derives = Derives::of(&input.attrs)?;
    if !derives.to_schema && !derives.into_params {
        return Err(Error::new_spanned(
            &input.ident,
            "`#[wernyx::dto]` documents the validation rules with utoipa: place it above a \
             `#[derive(...)]` that includes `ToSchema` (request bodies) or `IntoParams` \
             (path and query parameters)",
        ));
    }
    reject_container_default(&input.attrs)?;
    let Data::Struct(data) = &mut input.data else {
        return Err(Error::new_spanned(
            &input.ident,
            "`#[wernyx::dto]` only supports structs with named fields",
        ));
    };
    let Fields::Named(fields) = &mut data.fields else {
        return Err(Error::new_spanned(
            &input.ident,
            "`#[wernyx::dto]` only supports structs with named fields",
        ));
    };

    let mut errors: Option<Error> = None;
    for field in &mut fields.named {
        match non_null(field) {
            Ok(None) => {}
            Ok(Some(inner)) => {
                if derives.to_schema {
                    field.attrs.push(parse_quote!(#[schema(nullable = false)]));
                }
                // `skip_serializing_if` keeps schemars from documenting `None` as a `null`
                // default; it only affects the schema.
                let with = LitStr::new(&inner.to_token_stream().to_string(), Span::call_site());
                let schemars = quote!(schemars(
                    with = #with,
                    skip_serializing_if = "::core::option::Option::is_none"
                ));
                for predicate in &derives.json_schema {
                    field.attrs.push(match predicate {
                        None => parse_quote!(#[#schemars]),
                        Some(predicate) => parse_quote!(#[cfg_attr(#predicate, #schemars)]),
                    });
                }
            }
            Err(error) => match &mut errors {
                Some(errors) => errors.combine(error),
                None => errors = Some(error),
            },
        }
        match documentation(field) {
            Ok(items) if items.is_empty() => {}
            Ok(items) => {
                if derives.to_schema {
                    field.attrs.push(parse_quote!(#[schema(#(#items),*)]));
                }
                if derives.into_params {
                    field.attrs.push(parse_quote!(#[param(#(#items),*)]));
                }
            }
            Err(error) => match &mut errors {
                Some(errors) => errors.combine(error),
                None => errors = Some(error),
            },
        }
    }
    match errors {
        Some(errors) => Err(errors),
        None => Ok(input.into_token_stream()),
    }
}

/// The derives that read the generated attributes.
struct Derives {
    to_schema: bool,
    into_params: bool,
    /// Each `JsonSchema` derive, with the `cfg_attr` predicate it is under, if any.
    json_schema: Vec<Option<Meta>>,
}

impl Derives {
    fn of(attrs: &[Attribute]) -> Result<Self> {
        let mut derives = Self {
            to_schema: false,
            into_params: false,
            json_schema: Vec::new(),
        };
        for attr in attrs {
            if attr.path().is_ident("derive") {
                derives.read(&attr.meta, None)?;
            } else if attr.path().is_ident("cfg_attr") {
                let mut items = attr
                    .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)?
                    .into_iter();
                let Some(predicate) = items.next() else {
                    continue;
                };
                for item in items.filter(|item| item.path().is_ident("derive")) {
                    derives.read(&item, Some(&predicate))?;
                }
            }
        }
        Ok(derives)
    }

    fn read(&mut self, derive: &Meta, predicate: Option<&Meta>) -> Result<()> {
        let paths = derive
            .require_list()?
            .parse_args_with(Punctuated::<Path, Token![,]>::parse_separated_nonempty)?;
        for path in paths {
            match path
                .segments
                .last()
                .map(|segment| segment.ident.to_string())
            {
                Some(name) if name == "ToSchema" && predicate.is_none() => self.to_schema = true,
                Some(name) if name == "IntoParams" && predicate.is_none() => {
                    self.into_params = true
                }
                Some(name) if name == "JsonSchema" => self.json_schema.push(predicate.cloned()),
                _ => {}
            }
        }
        Ok(())
    }
}

/// Deserializers of a change's field (`PATCH`): the field may be left out, but not be `null`.
const NON_NULL_DESERIALIZERS: &[&str] = &["trim_some", "trim_multiline_some", "non_null"];

/// The type inside the `Option` of a field read with a [`NON_NULL_DESERIALIZERS`] function,
/// which its schemas show without `null`.
fn non_null(field: &Field) -> Result<Option<Type>> {
    let mut deserializer = None;
    let mut default = false;
    for attr in field
        .attrs
        .iter()
        .filter(|attr| attr.path().is_ident("serde"))
    {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("deserialize_with") {
                let function: LitStr = meta.value()?.parse()?;
                let path: Path = function.parse()?;
                if path.segments.last().is_some_and(|segment| {
                    NON_NULL_DESERIALIZERS
                        .iter()
                        .any(|name| segment.ident == name)
                }) {
                    deserializer = Some(function);
                }
                return Ok(());
            }
            if meta.path.is_ident("default") {
                default = true;
            }
            skip_value(meta.input)
        })?;
    }
    let Some(deserializer) = deserializer else {
        return Ok(None);
    };
    let Some(inner) = option_argument(&field.ty) else {
        return Err(Error::new_spanned(
            &field.ty,
            "a field read with `trim_some` or `non_null` is a change that may be left out: \
             declare it as `Option<...>`",
        ));
    };
    if !default {
        return Err(Error::new(
            deserializer.span(),
            "a field read with `trim_some` or `non_null` may be left out: add `default` \
             (`#[serde(default, deserialize_with = \"...\")]`)",
        ));
    }
    if let Some(key) = declared_keys(&field.attrs)?
        .into_iter()
        .find(|key| key == "nullable")
    {
        return Err(Error::new(
            key.span(),
            "`nullable` is documented from `deserialize_with`: `trim_some` and `non_null` \
             reject `null`; remove it here",
        ));
    }
    Ok(Some(inner.clone()))
}

/// A container `#[serde(default)]` takes each value from the struct's `Default`, which the
/// macro cannot see; per-field defaults keep a single, visible source.
fn reject_container_default(attrs: &[Attribute]) -> Result<()> {
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("serde")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("default") {
                return Err(meta.error(
                    "`#[wernyx::dto]` documents defaults per field: move `#[serde(default)]` \
                     to each field that has one",
                ));
            }
            skip_value(meta.input)
        })?;
    }
    Ok(())
}

/// Keys of `#[schema]`/`#[param]` that `#[wernyx::dto]` derives. Writing them by hand would
/// document something that nothing enforces, or repeat what is already enforced.
const DERIVED_KEYS: &[&str] = &[
    "min_length",
    "max_length",
    "min_items",
    "max_items",
    "minimum",
    "maximum",
    "exclusive_minimum",
    "exclusive_maximum",
    "default",
];

/// The `#[schema]`/`#[param]` items derived from the field's `#[validate]` and `#[serde]`.
fn documentation(field: &Field) -> Result<Vec<TokenStream2>> {
    let declared = declared_keys(&field.attrs)?;
    if let Some(key) = declared
        .iter()
        .find(|key| DERIVED_KEYS.iter().any(|derived| key == derived))
    {
        let message = if key == "default" {
            "`default` is documented from `#[serde(default)]` or `#[serde(default = \"...\")]`, \
             which is what applies it; remove it here"
                .to_owned()
        } else {
            format!(
                "`{key}` is documented from `#[validate(...)]` (`length` or `range`), which is \
                 what enforces it; declare it there and remove it here"
            )
        };
        return Err(Error::new(key.span(), message));
    }

    let mut items = Vec::new();
    for attr in field
        .attrs
        .iter()
        .filter(|attr| attr.path().is_ident("validate"))
    {
        attr.parse_nested_meta(|meta| validation(&meta, &field.ty, &mut items))?;
    }
    if items.iter().any(|item| starts_with(item, "format"))
        && let Some(key) = declared.iter().find(|key| *key == "format")
    {
        return Err(Error::new(
            key.span(),
            "`format` is documented from `#[validate(email)]` or `#[validate(url)]`; remove it \
             here",
        ));
    }
    for attr in field
        .attrs
        .iter()
        .filter(|attr| attr.path().is_ident("serde"))
    {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("default") {
                if meta.input.peek(Token![=]) {
                    let function: LitStr = meta.value()?.parse()?;
                    let path: ExprPath = function.parse()?;
                    items.push(quote_spanned!(function.span()=> default = #path));
                } else if !is_option(&field.ty) {
                    // `None` is what an absent optional field means already.
                    let ty = &field.ty;
                    items.push(quote!(default = <#ty as ::core::default::Default>::default));
                }
                return Ok(());
            }
            skip_value(meta.input)
        })?;
    }
    Ok(items)
}

/// Translates one validator of `#[validate(...)]`. Validators without an OpenAPI
/// equivalent (`custom`, `regex`, `non_control_character`...) are left alone.
fn validation(meta: &ParseNestedMeta, ty: &Type, items: &mut Vec<TokenStream2>) -> Result<()> {
    if meta.path.is_ident("length") {
        let (min, max) = match length_kind(ty) {
            Some(Length::Characters) => ("min_length", "max_length"),
            Some(Length::Items) => ("min_items", "max_items"),
            None => {
                return Err(meta.error(
                    "`#[wernyx::dto]` cannot tell whether `length` counts characters or items \
                     for this type; use `String`, `&str`, `Cow<str>`, `Vec`, a set, a slice or \
                     an array, optionally inside `Option`",
                ));
            }
        };
        meta.parse_nested_meta(|bound| {
            let span = bound.path.segments[0].ident.span();
            if bound.path.is_ident("min") {
                push(items, min, span, number(&bound)?);
            } else if bound.path.is_ident("max") {
                push(items, max, span, number(&bound)?);
            } else if bound.path.is_ident("equal") {
                let value = number(&bound)?;
                push(items, min, span, value.clone());
                push(items, max, span, value);
            } else {
                skip_value(bound.input)?;
            }
            Ok(())
        })
    } else if meta.path.is_ident("range") {
        meta.parse_nested_meta(|bound| {
            let span = bound.path.segments[0].ident.span();
            let key = ["min", "max", "exclusive_min", "exclusive_max"]
                .into_iter()
                .zip([
                    "minimum",
                    "maximum",
                    "exclusive_minimum",
                    "exclusive_maximum",
                ])
                .find(|(validator, _)| bound.path.is_ident(validator))
                .map(|(_, openapi)| openapi);
            match key {
                Some(key) => push(items, key, span, number(&bound)?),
                None => skip_value(bound.input)?,
            }
            Ok(())
        })
    } else if meta.path.is_ident("email") || meta.path.is_ident("url") {
        let format = if meta.path.is_ident("email") {
            format_ident!("Email")
        } else {
            format_ident!("Uri")
        };
        items.push(quote!(format = #format));
        skip_value(meta.input)
    } else {
        skip_value(meta.input)
    }
}

fn push(items: &mut Vec<TokenStream2>, key: &str, span: Span, value: TokenStream2) {
    let key = syn::Ident::new(key, span);
    items.push(quote!(#key = #value));
}

/// utoipa only accepts numeric literals, so the bound must be one to appear in OpenAPI.
fn number(bound: &ParseNestedMeta) -> Result<TokenStream2> {
    let input = bound.value()?;
    let minus: Option<Token![-]> = input.parse()?;
    if input.peek(syn::LitInt) || input.peek(syn::LitFloat) {
        let literal: Lit = input.parse()?;
        Ok(quote!(#minus #literal))
    } else {
        Err(input.error(
            "`#[wernyx::dto]` needs a numeric literal here to document the same limit in \
             OpenAPI",
        ))
    }
}

enum Length {
    Characters,
    Items,
}

fn length_kind(ty: &Type) -> Option<Length> {
    match ty {
        Type::Reference(reference) => length_kind(&reference.elem),
        Type::Group(group) => length_kind(&group.elem),
        Type::Paren(paren) => length_kind(&paren.elem),
        Type::Slice(_) | Type::Array(_) => Some(Length::Items),
        Type::Path(path) if path.qself.is_none() => {
            let segment = path.path.segments.last()?;
            match segment.ident.to_string().as_str() {
                "Option" | "Box" | "Cow" => length_kind(first_type_argument(&segment.arguments)?),
                "String" | "str" => Some(Length::Characters),
                "Vec" | "VecDeque" | "LinkedList" | "BinaryHeap" | "HashSet" | "BTreeSet"
                | "IndexSet" => Some(Length::Items),
                _ => None,
            }
        }
        _ => None,
    }
}

fn is_option(ty: &Type) -> bool {
    option_argument(ty).is_some()
}

/// `T` of `Option<T>`.
fn option_argument(ty: &Type) -> Option<&Type> {
    match ty {
        Type::Group(group) => option_argument(&group.elem),
        Type::Paren(paren) => option_argument(&paren.elem),
        Type::Path(path) if path.qself.is_none() => {
            let segment = path.path.segments.last()?;
            if segment.ident != "Option" {
                return None;
            }
            first_type_argument(&segment.arguments)
        }
        _ => None,
    }
}

fn first_type_argument(arguments: &PathArguments) -> Option<&Type> {
    let PathArguments::AngleBracketed(arguments) = arguments else {
        return None;
    };
    arguments.args.iter().find_map(|argument| match argument {
        GenericArgument::Type(ty) => Some(ty),
        _ => None,
    })
}

/// The top-level keys of the field's `#[schema(...)]` and `#[param(...)]` attributes.
fn declared_keys(attrs: &[Attribute]) -> Result<Vec<syn::Ident>> {
    let mut keys = Vec::new();
    for attr in attrs
        .iter()
        .filter(|attr| attr.path().is_ident("schema") || attr.path().is_ident("param"))
    {
        keys.extend(top_level_keys(attr.meta.require_list()?.tokens.clone()));
    }
    Ok(keys)
}

fn starts_with(item: &TokenStream2, key: &str) -> bool {
    matches!(item.clone().into_iter().next(), Some(TokenTree::Ident(ident)) if ident == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expanded(item: TokenStream2) -> String {
        expand(TokenStream2::new(), item).unwrap().to_string()
    }

    fn error(item: TokenStream2) -> String {
        expand(TokenStream2::new(), item).unwrap_err().to_string()
    }

    #[test]
    fn translates_validation_and_serde_defaults_into_schema_items() {
        let output = expanded(quote! {
            #[derive(Deserialize, ToSchema, Validate)]
            struct Create {
                #[validate(length(min = 1, max = 100), non_control_character)]
                #[schema(example = "Keyboard")]
                name: String,
                #[validate(length(equal = 2))]
                tags: Option<Vec<String>>,
                #[validate(range(min = -5, exclusive_max = 2.5, message = "out of range"))]
                score: f64,
                #[validate(email)]
                email: String,
                #[serde(default = "default_limit")]
                limit: u16,
                #[serde(default)]
                sort: Sort,
                #[serde(default)]
                note: Option<String>,
            }
        });
        for expected in [
            "# [schema (min_length = 1 , max_length = 100)]",
            "# [schema (example = \"Keyboard\")]",
            "# [schema (min_items = 2 , max_items = 2)]",
            "# [schema (minimum = - 5 , exclusive_maximum = 2.5)]",
            "# [schema (format = Email)]",
            "# [schema (default = default_limit)]",
            "# [schema (default = < Sort as :: core :: default :: Default > :: default)]",
        ] {
            assert!(output.contains(expected), "{expected} not in {output}");
        }
        assert!(!output.contains("Option < String > as"), "{output}");
    }

    #[test]
    fn changes_are_documented_without_null() {
        let output = expanded(quote! {
            #[derive(Deserialize, ToSchema, Validate)]
            #[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
            struct Update {
                #[serde(default, deserialize_with = "wernyx::input::trim_some")]
                #[validate(length(min = 1, max = 100))]
                name: Option<String>,
                #[serde(default, deserialize_with = "non_null")]
                stock: Option<u32>,
                #[serde(default, deserialize_with = "wernyx::input::trim_multiline_some")]
                description: Option<String>,
                #[serde(default)]
                note: Option<String>,
            }
        });
        for expected in [
            "# [schema (nullable = false)]",
            "# [cfg_attr (feature = \"mcp\" , schemars (with = \"String\" ,",
            "# [cfg_attr (feature = \"mcp\" , schemars (with = \"u32\" ,",
            "skip_serializing_if = \"::core::option::Option::is_none\"",
        ] {
            assert!(output.contains(expected), "{expected} not in {output}");
        }
        assert_eq!(output.matches("nullable = false").count(), 3, "{output}");

        let output = expanded(quote! {
            #[derive(Deserialize, ToSchema, JsonSchema)]
            struct Update {
                #[serde(default, deserialize_with = "non_null")]
                stock: Option<Vec<u8>>,
            }
        });
        assert!(
            output.contains("# [schemars (with = \"Vec < u8 >\" ,"),
            "{output}"
        );
    }

    #[test]
    fn changes_must_be_optional_with_a_default() {
        for (item, expected) in [
            (
                quote! {
                    #[derive(ToSchema)]
                    struct Update {
                        #[serde(default, deserialize_with = "trim_some")]
                        name: String,
                    }
                },
                "declare it as `Option<...>`",
            ),
            (
                quote! {
                    #[derive(ToSchema)]
                    struct Update {
                        #[serde(deserialize_with = "non_null")]
                        stock: Option<u32>,
                    }
                },
                "add `default`",
            ),
            (
                quote! {
                    #[derive(ToSchema)]
                    struct Update {
                        #[serde(default, deserialize_with = "non_null")]
                        #[schema(nullable)]
                        stock: Option<u32>,
                    }
                },
                "`nullable` is documented from `deserialize_with`",
            ),
        ] {
            let message = error(item);
            assert!(message.contains(expected), "{message}");
        }
    }

    #[test]
    fn query_parameters_get_param_items() {
        let output = expanded(quote! {
            #[derive(Deserialize, IntoParams, Validate)]
            #[into_params(parameter_in = Query)]
            struct List {
                #[validate(range(min = 1, max = 100))]
                limit: u16,
            }
        });
        assert!(
            output.contains("# [param (minimum = 1 , maximum = 100)]"),
            "{output}"
        );
        assert!(!output.contains("# [schema"), "{output}");
    }

    #[test]
    fn hand_written_constraints_and_defaults_are_rejected() {
        let message = error(quote! {
            #[derive(ToSchema, Validate)]
            struct Create {
                #[validate(length(min = 1))]
                #[schema(example = "x", max_length = 100)]
                name: String,
            }
        });
        assert!(
            message.contains("`max_length` is documented from `#[validate"),
            "{message}"
        );

        let message = error(quote! {
            #[derive(IntoParams)]
            struct List {
                #[param(value_type = HashMap<String, u8>, default = 20)]
                limit: u16,
            }
        });
        assert!(
            message.contains("`default` is documented from `#[serde"),
            "{message}"
        );

        let message = error(quote! {
            #[derive(ToSchema, Validate)]
            struct Create {
                #[validate(email)]
                #[schema(format = Email)]
                email: String,
            }
        });
        assert!(message.contains("`format` is documented"), "{message}");
    }

    #[test]
    fn unsupported_inputs_are_rejected() {
        let cases = [
            (
                quote! {
                    #[derive(ToSchema, Validate)]
                    struct Create { #[validate(length(max = MAX))] name: String }
                },
                "needs a numeric literal",
            ),
            (
                quote! {
                    #[derive(ToSchema, Validate)]
                    struct Create { #[validate(length(max = 3))] name: Name }
                },
                "cannot tell whether `length` counts characters or items",
            ),
            (
                quote! {
                    #[derive(Deserialize, Validate)]
                    struct Create { name: String }
                },
                "`ToSchema` (request bodies) or `IntoParams`",
            ),
            (
                quote! {
                    #[derive(ToSchema)]
                    #[serde(rename_all = "camelCase", default)]
                    struct Create { name: String }
                },
                "move `#[serde(default)]` to each field",
            ),
            (
                quote! {
                    #[derive(ToSchema)]
                    enum Kind { A }
                },
                "only supports structs with named fields",
            ),
        ];
        for (item, expected) in cases {
            let message = error(item);
            assert!(message.contains(expected), "{expected} not in {message}");
        }
        let message = expand(
            quote!(strict),
            quote!(
                struct A;
            ),
        )
        .unwrap_err();
        assert!(message.to_string().contains("takes no arguments"));
    }
}
