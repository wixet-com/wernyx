//! `#[wernyx::endpoint]`: the OpenAPI security, parameters and request body of a handler,
//! derived from its signature.

use proc_macro2::{Span, TokenStream, TokenTree};
use quote::{ToTokens, quote_spanned};
use syn::{
    Attribute, Error, FnArg, GenericArgument, ItemFn, Meta, PathArguments, Result, Signature, Type,
    spanned::Spanned,
};

use crate::tokens::top_level_keys;

/// Must match `BEARER_SCHEME` in wernyx (`src/http.rs`), the scheme `Application` adds to the
/// document; its `tests/endpoint.rs` checks that both agree.
const BEARER_SCHEME: &str = "bearerAuth";

pub(crate) fn expand(args: TokenStream, item: TokenStream) -> Result<TokenStream> {
    if !args.is_empty() {
        return Err(Error::new_spanned(
            args,
            "`#[wernyx::endpoint]` takes no arguments: the security comes from the signature",
        ));
    }
    let mut function: ItemFn = syn::parse2(item)?;
    let auth = Auth::of(&function.sig)?;
    let Some(path) = function.attrs.iter_mut().find(|attr| is_utoipa_path(attr)) else {
        return Err(Error::new_spanned(
            &function.sig.ident,
            "`#[wernyx::endpoint]` completes the handler's `#[utoipa::path(...)]`: place it \
             right above that attribute",
        ));
    };
    let Meta::List(list) = &mut path.meta else {
        return Err(Error::new_spanned(
            &path.meta,
            "`#[utoipa::path(...)]` needs its arguments",
        ));
    };
    if let Some(key) = top_level_keys(list.tokens.clone())
        .into_iter()
        .find(|key| key == "security")
    {
        return Err(Error::new(
            key.span(),
            "`security` is derived from the handler's signature: `CurrentUser` requires \
             `bearerAuth`, `OptionalUser` makes it optional and neither leaves the operation \
             public; remove it here",
        ));
    }
    let inputs = Inputs::of(&function.sig)?;
    let keys = top_level_keys(list.tokens.clone());
    for (key, derived, extractors) in [
        (
            "params",
            !inputs.params.is_empty(),
            "`ValidatedPath` and `ValidatedQuery`",
        ),
        ("request_body", inputs.body.is_some(), "`ValidatedJson`"),
    ] {
        if let Some(key) = keys.iter().find(|found| *found == key)
            && derived
        {
            return Err(Error::new(
                key.span(),
                format!(
                    "`{key}` is derived from the handler's {extractors} extractors; remove it here"
                ),
            ));
        }
    }
    let mut items = Vec::new();
    // utoipa names the operation after the function, and every operation of a module per file
    // is called `handler`; its module's name is the one that tells them apart.
    if function.sig.ident == "handler" && !keys.iter().any(|key| key == "operation_id") {
        items.push(quote_spanned!(function.sig.ident.span()=>
            operation_id = ::wernyx::__private::operation_id(::core::module_path!(), "handler")
        ));
    }
    if let Some(security) = auth.security() {
        items.push(security);
    }
    if !inputs.params.is_empty() {
        let params = &inputs.params;
        items.push(quote_spanned!(params[0].span()=> params(#(#params),*)));
    }
    if let Some(body) = &inputs.body {
        items.push(quote_spanned!(body.span()=> request_body = #body));
    }
    for item in items {
        let ends_with_comma = matches!(
            list.tokens.clone().into_iter().last(),
            Some(TokenTree::Punct(punct)) if punct.as_char() == ','
        );
        if !list.tokens.is_empty() && !ends_with_comma {
            list.tokens.extend(quote_spanned!(item.span()=> ,));
        }
        list.tokens.extend(item);
    }
    Ok(function.into_token_stream())
}

/// The documented input of the handler, from its `Validated*` extractors.
struct Inputs<'a> {
    /// `ValidatedPath<T>` and `ValidatedQuery<T>`, in the order of the signature.
    params: Vec<&'a Type>,
    /// `ValidatedJson<T>`.
    body: Option<&'a Type>,
}

impl<'a> Inputs<'a> {
    fn of(signature: &'a Signature) -> Result<Self> {
        let mut inputs = Self {
            params: Vec::new(),
            body: None,
        };
        for input in &signature.inputs {
            let FnArg::Typed(argument) = input else {
                continue;
            };
            let Some(name) = extractor(&argument.ty) else {
                continue;
            };
            if !matches!(
                name.as_str(),
                "ValidatedPath" | "ValidatedQuery" | "ValidatedJson"
            ) {
                continue;
            }
            let Some(inner) = only_type_argument(&argument.ty) else {
                return Err(Error::new_spanned(
                    &argument.ty,
                    format!("write the input type as `{name}<T>` so it can be documented"),
                ));
            };
            if name == "ValidatedJson" {
                inputs.body = Some(inner);
            } else {
                inputs.params.push(inner);
            }
        }
        Ok(inputs)
    }
}

/// `T` in `Extractor<T>`.
fn only_type_argument(ty: &Type) -> Option<&Type> {
    match ty {
        Type::Group(group) => only_type_argument(&group.elem),
        Type::Paren(paren) => only_type_argument(&paren.elem),
        Type::Path(path) => {
            let PathArguments::AngleBracketed(arguments) = &path.path.segments.last()?.arguments
            else {
                return None;
            };
            let mut types = arguments.args.iter().filter_map(|argument| match argument {
                GenericArgument::Type(ty) => Some(ty),
                _ => None,
            });
            let ty = types.next()?;
            types.next().is_none().then_some(ty)
        }
        _ => None,
    }
}

/// `#[utoipa::path(...)]`, or `#[path(...)]` with `utoipa::path` imported.
fn is_utoipa_path(attr: &Attribute) -> bool {
    let segments: Vec<String> = attr
        .path()
        .segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect();
    segments == ["utoipa", "path"] || segments == ["path"]
}

/// How the handler obtains the user, from the types of its arguments.
enum Auth {
    Public,
    Required(Span),
    Optional(Span),
}

impl Auth {
    fn of(signature: &Signature) -> Result<Self> {
        let mut auth = Self::Public;
        for input in &signature.inputs {
            let FnArg::Typed(argument) = input else {
                continue;
            };
            let found = match extractor(&argument.ty).as_deref() {
                Some("CurrentUser") => Self::Required(argument.ty.span()),
                Some("OptionalUser") => Self::Optional(argument.ty.span()),
                _ => continue,
            };
            if !matches!(auth, Self::Public) {
                return Err(Error::new_spanned(
                    &argument.ty,
                    "a handler extracts the user once: use either `CurrentUser` or \
                     `OptionalUser`",
                ));
            }
            auth = found;
        }
        Ok(auth)
    }

    /// The `security(...)` item for `#[utoipa::path]`; none for a public operation.
    fn security(&self) -> Option<TokenStream> {
        match self {
            Self::Public => None,
            Self::Required(span) => Some(quote_spanned!(*span=> security((#BEARER_SCHEME = [])))),
            // `()` is the alternative without credentials.
            Self::Optional(span) => {
                Some(quote_spanned!(*span=> security((), (#BEARER_SCHEME = []))))
            }
        }
    }
}

/// The name of the argument's type (`CurrentUser` in `wernyx::auth::CurrentUser<User>`).
fn extractor(ty: &Type) -> Option<String> {
    match ty {
        Type::Group(group) => extractor(&group.elem),
        Type::Paren(paren) => extractor(&paren.elem),
        Type::Path(path) if path.qself.is_none() => path
            .path
            .segments
            .last()
            .map(|segment| segment.ident.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::*;

    fn expanded(item: TokenStream) -> String {
        expand(TokenStream::new(), item).unwrap().to_string()
    }

    fn error(item: TokenStream) -> String {
        expand(TokenStream::new(), item).unwrap_err().to_string()
    }

    #[test]
    fn security_follows_the_user_extractor() {
        let required = expanded(quote! {
            #[utoipa::path(get, path = "/me", responses((status = 200)))]
            async fn me(State(s): State<S>, CurrentUser(user): wernyx::auth::CurrentUser<User>) {}
        });
        assert!(
            required.contains("responses ((status = 200)) , security ((\"bearerAuth\" = [])))]"),
            "{required}"
        );

        let optional = expanded(quote! {
            #[utoipa::path(get, path = "/items", responses((status = 200)),)]
            async fn list(OptionalUser(user): OptionalUser<User>) {}
        });
        assert!(
            optional.contains(", security (() , (\"bearerAuth\" = [])))]"),
            "{optional}"
        );
        assert!(!optional.contains(", ,"), "{optional}");

        let public = expanded(quote! {
            #[utoipa::path(get, path = "/ping", responses((status = 204)))]
            async fn ping() {}
        });
        assert!(!public.contains("security"), "{public}");
        assert!(!public.contains("operation_id"), "{public}");
    }

    #[test]
    fn handlers_are_named_after_their_module() {
        let named = expanded(quote! {
            #[utoipa::path(get, path = "/items", responses((status = 200)))]
            async fn handler() {}
        });
        assert!(
            named.contains(
                "operation_id = :: wernyx :: __private :: operation_id \
                 (:: core :: module_path ! () , \"handler\")"
            ),
            "{named}"
        );
        let explicit = expanded(quote! {
            #[utoipa::path(get, path = "/items", operation_id = "list", responses((status = 200)))]
            async fn handler() {}
        });
        assert_eq!(explicit.matches("operation_id").count(), 1, "{explicit}");
    }

    #[test]
    fn params_and_body_follow_the_validated_extractors() {
        let create = expanded(quote! {
            #[utoipa::path(post, path = "/users/{id}/items", responses((status = 201)))]
            async fn create(
                State(s): State<S>,
                ValidatedPath(path): ValidatedPath<IdRequest>,
                ValidatedQuery(query): wernyx::http::ValidatedQuery<ListQuery<Sort, Filters>>,
                ValidatedJson(body): ValidatedJson<CreateRequest>,
            ) {}
        });
        assert!(
            create.contains(
                "responses ((status = 201)) , params (IdRequest , ListQuery < Sort , Filters >) \
                 , request_body = CreateRequest)]"
            ),
            "{create}"
        );

        let plain = expanded(quote! {
            #[utoipa::path(get, path = "/ping", params(Header), responses((status = 204)))]
            async fn ping(Json(body): Json<Value>) {}
        });
        assert!(
            plain.contains("params (Header) , responses ((status = 204)))]"),
            "{plain}"
        );
    }

    #[test]
    fn hand_written_security_and_misuse_are_rejected() {
        let cases = [
            (
                quote! {
                    #[utoipa::path(get, path = "/me", security(("bearerAuth" = [])))]
                    async fn me(CurrentUser(user): CurrentUser<User>) {}
                },
                "`security` is derived from the handler's signature",
            ),
            (
                // Documented as protected while the handler does not extract the user.
                quote! {
                    #[utoipa::path(get, path = "/items", security(("bearerAuth" = [])))]
                    async fn list() {}
                },
                "`security` is derived from the handler's signature",
            ),
            (
                quote! {
                    #[utoipa::path(get, path = "/items/{id}", params(IdRequest))]
                    async fn get(ValidatedPath(path): ValidatedPath<IdRequest>) {}
                },
                "`params` is derived from the handler's `ValidatedPath` and `ValidatedQuery`",
            ),
            (
                quote! {
                    #[utoipa::path(post, path = "/items", request_body = Other)]
                    async fn create(ValidatedJson(body): ValidatedJson<CreateRequest>) {}
                },
                "`request_body` is derived from the handler's `ValidatedJson`",
            ),
            (
                quote! {
                    #[utoipa::path(get, path = "/items")]
                    async fn list(query: ValidatedQuery) {}
                },
                "write the input type as `ValidatedQuery<T>`",
            ),
            (
                quote! { async fn me(CurrentUser(user): CurrentUser<User>) {} },
                "place it right above that attribute",
            ),
            (
                quote! {
                    #[utoipa::path(get, path = "/me")]
                    async fn me(a: CurrentUser<User>, b: OptionalUser<User>) {}
                },
                "use either `CurrentUser` or `OptionalUser`",
            ),
        ];
        for (item, expected) in cases {
            let message = error(item);
            assert!(message.contains(expected), "{expected} not in {message}");
        }
    }
}
