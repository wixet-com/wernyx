//! `#[wernyx_resource::operation]`: one async function, exposed as a REST handler and as an MCP
//! tool. Everything else (HTTP method and path, input source, status, MCP annotations and scope,
//! descriptions) is declared once in the attribute or derived from the function.

use proc_macro2::{Literal, Span, TokenStream};
use quote::{ToTokens, quote};
use syn::{
    Attribute, Error, Expr, FnArg, GenericArgument, GenericParam, Generics, Ident, ItemFn, Lit,
    LitInt, LitStr, Meta, Pat, PathArguments, Result, ReturnType, Type, meta::ParseNestedMeta,
    spanned::Spanned,
};

pub(crate) fn expand(args: TokenStream, item: TokenStream) -> Result<TokenStream> {
    let spec = Spec::parse(args)?;
    let function: ItemFn = syn::parse2(item)?;
    let signature = Operation::of(&function)?;
    let inputs = Inputs::of(&signature, spec.http.as_ref())?;
    let docs: Vec<&Attribute> = function
        .attrs
        .iter()
        .filter(|attr| attr.path().is_ident("doc"))
        .collect();
    let mut expanded = function.to_token_stream();
    expanded.extend(registration(&function, &signature, &spec));
    if let Some(http) = &spec.http {
        expanded.extend(http.handler(&function, &signature, &inputs, &docs)?);
    }
    if let Some(mcp) = &spec.mcp {
        let description = description(&docs);
        if description.is_empty() {
            return Err(Error::new_spanned(
                &function.sig.ident,
                "document the operation with a doc comment: it is the MCP tool's description \
                 and the OpenAPI summary",
            ));
        }
        expanded.extend(mcp.tool(
            spec.http.as_ref(),
            &function,
            &signature,
            &inputs,
            &description,
        )?);
    }
    Ok(expanded)
}

/// The attribute's arguments: where the operation is exposed.
struct Spec {
    http: Option<Http>,
    mcp: Option<Mcp>,
}

impl Spec {
    fn parse(args: TokenStream) -> Result<Self> {
        let mut spec = Self {
            http: None,
            mcp: None,
        };
        let parser = syn::meta::parser(|meta| {
            if meta.path.is_ident("http") {
                if spec.http.is_some() {
                    return Err(meta.error("`http` is declared once"));
                }
                spec.http = Some(Http::parse(&meta)?);
            } else if meta.path.is_ident("mcp") {
                if spec.mcp.is_some() {
                    return Err(meta.error("`mcp` is declared once"));
                }
                spec.mcp = Some(Mcp::parse(&meta)?);
            } else {
                return Err(meta.error("expected `http(...)` or `mcp`"));
            }
            Ok(())
        });
        syn::parse::Parser::parse2(parser, args)?;
        if spec.http.is_none() && spec.mcp.is_none() {
            return Err(Error::new(
                Span::call_site(),
                "declare where the operation is exposed: `http(get = \"/path\")`, `mcp` or both",
            ));
        }
        Ok(spec)
    }
}

/// The parts of the function the generated items need.
struct Operation<'a> {
    state: &'a Type,
    /// `U` in `user: Arc<U>`.
    user: &'a Type,
    /// The arguments after the user, in order: route parameters and the input.
    arguments: Vec<Argument<'a>>,
    /// `O` in `Result<O, ApplicationError>`; `None` for `()`.
    output: Option<&'a Type>,
}

/// An argument after the user.
struct Argument<'a> {
    /// The argument's name, when its pattern is a plain identifier.
    name: Option<&'a Ident>,
    ty: &'a Type,
}

impl<'a> Operation<'a> {
    fn of(function: &'a ItemFn) -> Result<Self> {
        let signature = &function.sig;
        if signature.asyncness.is_none() {
            return Err(Error::new_spanned(
                signature.fn_token,
                "an operation is an `async fn`",
            ));
        }
        let mut arguments = Vec::new();
        for input in &signature.inputs {
            match input {
                FnArg::Typed(argument) => arguments.push(Argument {
                    name: match &*argument.pat {
                        Pat::Ident(pattern) => Some(&pattern.ident),
                        _ => None,
                    },
                    ty: &argument.ty,
                }),
                FnArg::Receiver(receiver) => {
                    return Err(Error::new_spanned(
                        receiver,
                        "an operation is a free function: `(state, user: Arc<User>, input)`",
                    ));
                }
            }
        }
        if arguments.len() < 2 {
            return Err(Error::new_spanned(
                &signature.inputs,
                "an operation takes `(state, user: Arc<User>, input)`; the input is \
                 optional",
            ));
        }
        let mut arguments = arguments.into_iter();
        let state = arguments.next().unwrap().ty;
        let user = arguments.next().unwrap().ty;
        let arguments = arguments.collect();
        let user = generic_argument(user, "Arc").ok_or_else(|| {
            Error::new_spanned(
                user,
                "the second argument is the authenticated user, as `Arc<User>`",
            )
        })?;
        let ReturnType::Type(_, returned) = &signature.output else {
            return Err(Error::new_spanned(
                signature,
                "an operation returns `Result<Output, ApplicationError>`",
            ));
        };
        let output = generic_argument(returned, "Result").ok_or_else(|| {
            Error::new_spanned(
                returned,
                "an operation returns `Result<Output, ApplicationError>`",
            )
        })?;
        let output = match output {
            Type::Tuple(tuple) if tuple.elems.is_empty() => None,
            output => Some(output),
        };
        Ok(Self {
            state,
            user,
            arguments,
            output,
        })
    }
}

/// The arguments after the user, split by where they come from.
struct Inputs<'a> {
    /// Arguments named after the route's `{parameters}`.
    path: Vec<(&'a Ident, &'a Type)>,
    /// The other argument, if any: the query string or the body in HTTP.
    input: Option<&'a Argument<'a>>,
    /// The arguments in the function's order, as the generated code passes them.
    order: Vec<Passed<'a>>,
}

enum Passed<'a> {
    Path(&'a Ident),
    Input,
}

impl<'a> Inputs<'a> {
    fn of(operation: &'a Operation<'a>, http: Option<&Http>) -> Result<Self> {
        let parameters = http.map(Http::parameters).unwrap_or_default();
        let mut inputs = Self {
            path: Vec::new(),
            input: None,
            order: Vec::new(),
        };
        for argument in &operation.arguments {
            match argument.name {
                Some(name) if parameters.iter().any(|parameter| name == parameter) => {
                    inputs.path.push((name, argument.ty));
                    inputs.order.push(Passed::Path(name));
                }
                _ if inputs.input.is_some() => {
                    return Err(Error::new_spanned(
                        argument.ty,
                        "an operation takes one input besides the route's parameters; name \
                         each path parameter after its segment (`{id}` → `id: Uuid`)",
                    ));
                }
                _ => {
                    inputs.input = Some(argument);
                    inputs.order.push(Passed::Input);
                }
            }
        }
        if let Some(http) = http
            && let Some(missing) = parameters
                .iter()
                .find(|parameter| !inputs.path.iter().any(|(name, _)| name == parameter))
        {
            return Err(Error::new_spanned(
                &http.path,
                format!(
                    "the route's `{{{missing}}}` is an argument of the operation named \
                     `{missing}`, after the user"
                ),
            ));
        }
        if !inputs.path.is_empty()
            && let Some(input) = inputs.input
            && input.name.is_none()
        {
            return Err(Error::new_spanned(
                input.ty,
                "name the input with an identifier: next to path parameters it is a field of \
                 the tool's input",
            ));
        }
        Ok(inputs)
    }

    /// The arguments of the call to the operation, read from `path` and `input`.
    fn call(&self, path: TokenStream, input: TokenStream) -> TokenStream {
        let arguments = self.order.iter().map(|passed| match passed {
            Passed::Path(name) => quote!(#path.#name),
            Passed::Input => input.clone(),
        });
        quote!(#(, #arguments)*)
    }
}

/// `http(get = "/path", ...)`.
struct Http {
    method: Ident,
    path: LitStr,
    tag: Option<LitStr>,
    response: Option<LitStr>,
    status: Option<LitInt>,
    /// Application errors the operation documents: status and description.
    errors: Vec<(u16, LitStr)>,
    /// The `ConflictCode` type, or a tuple of them, of the operation's `409`s.
    conflicts: Option<Type>,
}

/// Where the HTTP handler reads the operation's input from, besides the path.
enum Source {
    Query,
    Body,
}

impl Http {
    fn parse(meta: &ParseNestedMeta) -> Result<Self> {
        let mut method: Option<(Ident, LitStr)> = None;
        let mut tag = None;
        let mut response = None;
        let mut status = None;
        let mut errors = Vec::new();
        let mut conflicts = None;
        meta.parse_nested_meta(|item| {
            let key = item
                .path
                .get_ident()
                .map(ToString::to_string)
                .unwrap_or_default();
            match key.as_str() {
                "get" | "post" | "put" | "patch" | "delete" => {
                    if method.is_some() {
                        return Err(item.error("an operation has one HTTP method"));
                    }
                    let path: LitStr = item.value()?.parse()?;
                    if !path.value().starts_with('/') {
                        return Err(Error::new_spanned(&path, "the path starts with `/`"));
                    }
                    method = Some((item.path.get_ident().cloned().unwrap(), path));
                }
                "tag" => tag = Some(item.value()?.parse()?),
                "response" => response = Some(item.value()?.parse()?),
                "status" => status = Some(item.value()?.parse()?),
                "forbidden" => errors.push((403, item.value()?.parse()?)),
                "not_found" => errors.push((404, item.value()?.parse()?)),
                "conflict" => {
                    let value = item.value()?;
                    if value.peek(LitStr) {
                        return Err(value.error(
                            "a conflict is a `ConflictCode` type, which gives its code and \
                             message: `conflict = SkuTaken` or `conflict = (SkuTaken, InUse)`",
                        ));
                    }
                    if conflicts.replace(value.parse::<Type>()?).is_some() {
                        return Err(item.error(
                            "declare the conflicts once, as a tuple: `conflict = (SkuTaken, InUse)`",
                        ));
                    }
                }
                _ => {
                    return Err(item.error(
                        "expected the method and path (`get = \"/items\"`, `post`, `put`, \
                         `patch` or `delete`), `tag`, `response`, `status`, `forbidden`, \
                         `not_found` or `conflict`",
                    ));
                }
            }
            Ok(())
        })?;
        let Some((method, path)) = method else {
            return Err(meta.error("declare the method and path: `http(get = \"/items\")`"));
        };
        Ok(Self {
            method,
            path,
            tag,
            response,
            status,
            errors,
            conflicts,
        })
    }

    fn is(&self, method: &str) -> bool {
        self.method == method
    }

    /// The names of the route's `{parameters}`.
    fn parameters(&self) -> Vec<String> {
        self.path
            .value()
            .split('{')
            .skip(1)
            .filter_map(|rest| rest.split_once('}'))
            .map(|(name, _)| name.trim_start_matches('*').to_owned())
            .collect()
    }

    /// The input besides path parameters is the query string for `get` and `delete`, and the
    /// JSON body for the rest.
    fn source(&self) -> Source {
        if self.is("get") || self.is("delete") {
            Source::Query
        } else {
            Source::Body
        }
    }

    /// `204` without output, `201` for `post` and `200` otherwise, unless `status` says
    /// another success status.
    fn status(&self, output: Option<&Type>) -> Result<(u16, &'static str, &'static str)> {
        let status = match &self.status {
            Some(status) => status.base10_parse::<u16>()?,
            None if output.is_none() => 204,
            None if self.is("post") => 201,
            None => 200,
        };
        let span = self
            .status
            .as_ref()
            .map_or_else(|| self.method.span(), |status| status.span());
        let (constant, description) = match status {
            200 => ("OK", "OK"),
            201 => ("CREATED", "Created"),
            202 => ("ACCEPTED", "Accepted"),
            204 => ("NO_CONTENT", "No content"),
            _ => return Err(Error::new(span, "`status` is 200, 201, 202 or 204")),
        };
        match (status, output) {
            (204, Some(_)) => Err(Error::new(
                span,
                "`204` has no body: return `Result<(), ApplicationError>`",
            )),
            (204, None) => Ok((status, constant, description)),
            (_, None) => Err(Error::new(
                span,
                "an operation without output responds `204`; remove `status`",
            )),
            _ => Ok((status, constant, description)),
        }
    }

    fn handler(
        &self,
        function: &ItemFn,
        operation: &Operation,
        inputs: &Inputs,
        docs: &[&Attribute],
    ) -> Result<TokenStream> {
        let Operation {
            state,
            user,
            output,
            ..
        } = operation;
        let method = &self.method;
        let path = &self.path;
        let (status, constant, default_description) = self.status(*output)?;
        let status = Literal::u16_unsuffixed(status);
        let constant = Ident::new(constant, self.method.span());
        let description = self
            .response
            .clone()
            .unwrap_or_else(|| LitStr::new(default_description, self.method.span()));
        let mut responses = vec![match output {
            Some(output) => quote!((status = #status, description = #description, body = #output)),
            None => quote!((status = #status, description = #description)),
        }];
        for (status, description) in &self.errors {
            let status = Literal::u16_unsuffixed(*status);
            responses.push(quote!(
                (status = #status, description = #description, body = ::wernyx::http::ApiErrorResponse)
            ));
        }
        if let Some(conflicts) = &self.conflicts {
            responses.push(quote!(::wernyx::http::Conflicts<#conflicts>));
        }
        let tag = self.tag.as_ref().map(|tag| quote!(, tag = #tag));
        let vis = &function.vis;
        let (path_type, path_argument) = if inputs.path.is_empty() {
            (None, None)
        } else {
            let fields = inputs.path.iter().map(|(name, ty)| quote!(#vis #name: #ty));
            (
                Some(quote! {
                    /// The route's parameters, extracted together.
                    #[doc(hidden)]
                    #[derive(::wernyx_resource::__private::serde::Deserialize, utoipa::IntoParams)]
                    #[serde(crate = "::wernyx_resource::__private::serde", deny_unknown_fields)]
                    #[into_params(parameter_in = Path)]
                    #vis struct __OperationPath { #(#fields),* }

                    impl ::wernyx::validator::Validate for __OperationPath {
                        fn validate(&self) -> ::core::result::Result<(), ::wernyx::validator::ValidationErrors> {
                            ::core::result::Result::Ok(())
                        }
                    }
                }),
                Some(quote!(
                    ::wernyx::http::ValidatedPath(__path): ::wernyx::http::ValidatedPath<__OperationPath>,
                )),
            )
        };
        let input_argument = inputs.input.map(|input| {
            let input = input.ty;
            match self.source() {
                Source::Query => quote!(
                    ::wernyx::http::ValidatedQuery(__input): ::wernyx::http::ValidatedQuery<#input>,
                ),
                Source::Body => quote!(
                    ::wernyx::http::ValidatedJson(__input): ::wernyx::http::ValidatedJson<#input>,
                ),
            }
        });
        let arguments = inputs.call(quote!(__path), quote!(__input));
        let name = &function.sig.ident;
        let turbofish = turbofish(&function.sig.generics);
        let call = quote!(#name #turbofish(__state, __user #arguments).await?);
        let status = quote!(::wernyx::axum::http::StatusCode::#constant);
        let (returned, body) = match output {
            Some(output) => (
                quote!((::wernyx::axum::http::StatusCode, ::wernyx::axum::Json<#output>)),
                quote!((#status, ::wernyx::axum::Json(#call))),
            ),
            None => (
                quote!(::wernyx::axum::http::StatusCode),
                quote!({
                    #call;
                    #status
                }),
            ),
        };
        let (generics, _, where_clause) = function.sig.generics.split_for_impl();
        Ok(quote! {
            #path_type

            #(#docs)*
            #[::wernyx::endpoint]
            #[utoipa::path(#method, path = #path, responses(#(#responses),*) #tag)]
            #vis async fn handler #generics (
                ::wernyx::axum::extract::State(__state): ::wernyx::axum::extract::State<#state>,
                ::wernyx::auth::CurrentUser(__user): ::wernyx::auth::CurrentUser<#user>,
                #path_argument
                #input_argument
            ) -> ::core::result::Result<#returned, ::wernyx::http::ApiError> #where_clause {
                ::core::result::Result::Ok(#body)
            }
        })
    }
}

/// `mcp` or `mcp(...)`.
struct Mcp {
    span: Span,
    name: Option<LitStr>,
    title: Option<LitStr>,
    kind: Option<(Kind, Span)>,
    additive: Option<Span>,
    idempotent: Option<Span>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Read,
    Write,
}

impl Mcp {
    fn parse(meta: &ParseNestedMeta) -> Result<Self> {
        let mut mcp = Self {
            span: meta.path.span(),
            name: None,
            title: None,
            kind: None,
            additive: None,
            idempotent: None,
        };
        if !meta.input.peek(syn::token::Paren) {
            return Ok(mcp);
        }
        meta.parse_nested_meta(|item| {
            let span = item.path.span();
            let key = item
                .path
                .get_ident()
                .map(ToString::to_string)
                .unwrap_or_default();
            match key.as_str() {
                "name" => mcp.name = Some(item.value()?.parse()?),
                "title" => mcp.title = Some(item.value()?.parse()?),
                "read" | "write" if mcp.kind.is_some() => {
                    return Err(item.error("a tool either reads or writes"));
                }
                "read" => mcp.kind = Some((Kind::Read, span)),
                "write" => mcp.kind = Some((Kind::Write, span)),
                "additive" => mcp.additive = Some(span),
                "idempotent" => mcp.idempotent = Some(span),
                _ => {
                    return Err(item.error(
                        "expected `name`, `title`, `read`, `write`, `additive` or `idempotent`",
                    ));
                }
            }
            Ok(())
        })?;
        Ok(mcp)
    }

    /// Read or write: `get` reads and the other methods write, unless the tool says so.
    fn kind(&self, http: Option<&Http>) -> Result<Kind> {
        let kind = match (self.kind, http) {
            (Some((Kind::Write, span)), Some(http)) if http.is("get") => {
                return Err(Error::new(
                    span,
                    "a `get` operation does not change data: it is a read tool",
                ));
            }
            (Some((kind, _)), _) => kind,
            (None, Some(http)) if http.is("get") => Kind::Read,
            (None, Some(_)) => Kind::Write,
            (None, None) => {
                return Err(Error::new(
                    self.span,
                    "without `http`, say whether the tool reads or writes: `mcp(read)` or \
                     `mcp(write)`",
                ));
            }
        };
        if kind == Kind::Read
            && let Some(span) = self.additive.or(self.idempotent)
        {
            return Err(Error::new(
                span,
                "a read tool is additive and idempotent by definition; these only qualify \
                 write tools",
            ));
        }
        Ok(kind)
    }

    fn tool(
        &self,
        http: Option<&Http>,
        function: &ItemFn,
        operation: &Operation,
        inputs: &Inputs,
        description: &str,
    ) -> Result<TokenStream> {
        let Operation {
            state,
            user,
            output,
            ..
        } = operation;
        let name = match &self.name {
            Some(name) => quote!(#name),
            None => quote!(::wernyx_resource::__private::module_name(
                ::core::module_path!()
            )),
        };
        let description = LitStr::new(description, Span::call_site());
        let vis = &function.vis;
        // Next to path parameters, the tool's input is an object with one field per argument:
        // the input keeps its own schema and `deny_unknown_fields`, which `flatten` would lose.
        let (input_struct, input_type, arguments) = match (inputs.path.is_empty(), inputs.input) {
            (true, Some(input)) => (None, input.ty.to_token_stream(), quote!(, __input)),
            (true, None) => (None, quote!(::wernyx::mcp::NoInput), quote!()),
            (false, input) => {
                let mut fields: Vec<TokenStream> = inputs
                    .path
                    .iter()
                    .map(|(name, ty)| quote!(#vis #name: #ty))
                    .collect();
                let mut validate = quote!(::core::result::Result::Ok(()));
                if let Some(Argument {
                    name: Some(name),
                    ty,
                }) = input
                {
                    fields.push(quote!(#vis #name: #ty));
                    let field = LitStr::new(&name.to_string(), name.span());
                    validate = quote!(::wernyx::validator::ValidationErrors::merge(
                        #validate,
                        #field,
                        ::wernyx::validator::Validate::validate(&self.#name),
                    ));
                }
                (
                    Some(quote! {
                        /// The tool's input: the route's parameters and the operation's input.
                        #[doc(hidden)]
                        #[derive(
                            ::wernyx_resource::__private::serde::Deserialize,
                            ::wernyx::schemars::JsonSchema
                        )]
                        #[serde(crate = "::wernyx_resource::__private::serde", deny_unknown_fields)]
                        #[schemars(crate = "::wernyx::schemars")]
                        #vis struct __OperationInput { #(#fields),* }

                        impl ::wernyx::validator::Validate for __OperationInput {
                            fn validate(&self) -> ::core::result::Result<(), ::wernyx::validator::ValidationErrors> {
                                #validate
                            }
                        }
                    }),
                    quote!(__OperationInput),
                    inputs.call(
                        quote!(__input),
                        input
                            .and_then(|input| input.name)
                            .map(|name| quote!(__input.#name))
                            .unwrap_or_default(),
                    ),
                )
            }
        };
        let operation_name = &function.sig.ident;
        let turbofish = turbofish(&function.sig.generics);
        let mut call = quote!(#operation_name #turbofish(__state, __user #arguments).await);
        if output.is_none() {
            call.extend(quote!(.map(|()| ::wernyx_resource::Done {})));
        }
        let handler = quote!(
            |__state: #state, __user: ::std::sync::Arc<#user>, __input: #input_type| async move {
                #call
            }
        );
        let mut tool = match self.kind(http)? {
            Kind::Read => {
                quote!(::wernyx::mcp::Tool::read_only(#name, #description, state, #handler))
            }
            Kind::Write => {
                let mut tool =
                    quote!(::wernyx::mcp::Tool::write(#name, #description, state, #handler));
                if self.additive.is_some() {
                    tool.extend(quote!(.additive()));
                }
                // `put` and `delete` are idempotent by HTTP's definition.
                if self.idempotent.is_some()
                    || http.is_some_and(|http| http.is("put") || http.is("delete"))
                {
                    tool.extend(quote!(.idempotent()));
                }
                tool
            }
        };
        if let Some(title) = &self.title {
            tool.extend(quote!(.title(#title)));
        }
        let doc = format!("The MCP tool of [`{operation_name}`], built with its state.");
        let (generics, _, where_clause) = function.sig.generics.split_for_impl();
        Ok(quote! {
            #input_struct

            #[doc = #doc]
            #vis fn tool #generics (state: #state) -> ::wernyx::mcp::Tool<#user> #where_clause {
                ::core::convert::Into::into(#tool)
            }
        })
    }
}

/// `__routes` and `__tools`: the operation added to a router and to a set of tools, with the same
/// signature whether it is exposed through REST, MCP or both, so `resource!` composes the
/// operations it does not generate without knowing how they are exposed. The state is any `S`
/// that provides the operation's state (and the `AuthService` for REST) through `FromRef`.
fn registration(function: &ItemFn, operation: &Operation, spec: &Spec) -> TokenStream {
    let Operation { state, user, .. } = operation;
    let vis = &function.vis;
    let turbofish = turbofish(&function.sig.generics);
    let mut generics = function.sig.generics.clone();
    generics.params.push(syn::parse_quote!(__S));
    let (generics, _, _) = generics.split_for_impl();
    let predicates = function
        .sig
        .generics
        .where_clause
        .as_ref()
        .map(|clause| {
            let predicates = clause.predicates.iter();
            quote!(#(#predicates,)*)
        })
        .unwrap_or_default();
    let routes = if spec.http.is_some() {
        quote! {
            #[doc(hidden)]
            #vis fn __routes #generics (
                router: ::wernyx::utoipa_axum::router::OpenApiRouter<__S>,
            ) -> ::wernyx::utoipa_axum::router::OpenApiRouter<__S>
            where
                #predicates
                __S: ::core::clone::Clone + ::core::marker::Send + ::core::marker::Sync + 'static,
                #state: ::wernyx::axum::extract::FromRef<__S>,
                ::wernyx::auth::AuthService<#user>: ::wernyx::axum::extract::FromRef<__S>,
            {
                router.routes(::wernyx::routes!(handler #turbofish))
            }
        }
    } else {
        quote! {
            #[doc(hidden)]
            #vis fn __routes #generics (
                router: ::wernyx::utoipa_axum::router::OpenApiRouter<__S>,
            ) -> ::wernyx::utoipa_axum::router::OpenApiRouter<__S>
            where
                #predicates
            {
                router
            }
        }
    };
    let tools = if spec.mcp.is_some() {
        quote! {
            #[doc(hidden)]
            #vis fn __tools #generics (
                tools: ::wernyx::mcp::Tools<#user>,
                state: &__S,
            ) -> ::wernyx::mcp::Tools<#user>
            where
                #predicates
                #state: ::wernyx::axum::extract::FromRef<__S>,
            {
                tools.tool(tool #turbofish(::wernyx::axum::extract::FromRef::from_ref(state)))
            }
        }
    } else {
        quote! {
            #[doc(hidden)]
            #vis fn __tools #generics (
                tools: ::wernyx::mcp::Tools<#user>,
                _state: &__S,
            ) -> ::wernyx::mcp::Tools<#user>
            where
                #predicates
            {
                tools
            }
        }
    };
    quote!(#routes #tools)
}

/// `T` in `Wrapper<T, ...>`, if the type is a path ending in `wrapper`.
fn generic_argument<'a>(ty: &'a Type, wrapper: &str) -> Option<&'a Type> {
    let Type::Path(path) = ty else {
        return None;
    };
    let segment = path.path.segments.last()?;
    if segment.ident != wrapper {
        return None;
    }
    let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return None;
    };
    arguments.args.iter().find_map(|argument| match argument {
        GenericArgument::Type(ty) => Some(ty),
        _ => None,
    })
}

/// `::<R, ...>` to call the operation with the generated item's own type parameters.
fn turbofish(generics: &Generics) -> Option<TokenStream> {
    let parameters: Vec<&Ident> = generics
        .params
        .iter()
        .filter_map(|parameter| match parameter {
            GenericParam::Type(parameter) => Some(&parameter.ident),
            GenericParam::Const(parameter) => Some(&parameter.ident),
            GenericParam::Lifetime(_) => None,
        })
        .collect();
    (!parameters.is_empty()).then(|| quote!(::<#(#parameters),*>))
}

/// The doc comment as plain text: one line per source line, without the leading space.
fn description(docs: &[&Attribute]) -> String {
    let lines: Vec<String> = docs
        .iter()
        .filter_map(|attr| match &attr.meta {
            Meta::NameValue(pair) => match &pair.value {
                Expr::Lit(literal) => match &literal.lit {
                    Lit::Str(text) => Some(text.value()),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        })
        .map(|line| {
            line.strip_prefix(' ')
                .unwrap_or(&line)
                .trim_end()
                .to_owned()
        })
        .collect();
    lines.join("\n").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::*;

    fn expanded(args: TokenStream, item: TokenStream) -> String {
        expand(args, item).unwrap().to_string()
    }

    fn error(args: TokenStream, item: TokenStream) -> String {
        expand(args, item).unwrap_err().to_string()
    }

    fn list() -> TokenStream {
        quote! {
            /// Lists the user's items.
            ///
            /// Filtered by name.
            pub async fn list_items<R: Repository>(
                use_cases: UseCases<R>,
                user: Arc<User>,
                query: ListQuery<Sort, Filters>,
            ) -> Result<CursorPage<Item>, ApplicationError> {
                use_cases.list(user.id, query).await
            }
        }
    }

    #[test]
    fn http_handlers_read_the_input_from_the_route_and_method() {
        let list = expanded(quote!(http(get = "/items", tag = "Items")), list());
        assert!(
            list.contains(
                "# [utoipa :: path (get , path = \"/items\" , responses ((status = 200 , \
                 description = \"OK\" , body = CursorPage < Item >)) , tag = \"Items\")]"
            ),
            "{list}"
        );
        assert!(list.contains("# [:: wernyx :: endpoint]"), "{list}");
        assert!(
            list.contains("pub async fn handler < R : Repository > ("),
            "{list}"
        );
        assert!(
            list.contains(":: wernyx :: http :: ValidatedQuery < ListQuery < Sort , Filters > >"),
            "{list}"
        );
        assert!(
            list.contains("list_items :: < R > (__state , __user , __input) . await ?"),
            "{list}"
        );
        // The docs go to the handler too: they are the OpenAPI summary and description.
        assert_eq!(list.matches("Lists the user's items.").count(), 2, "{list}");
        assert!(!list.contains("fn tool"), "{list}");

        let delete = expanded(
            quote!(http(delete = "/items/{id}", not_found = "Item not found")),
            quote! {
                /// Deletes an item.
                async fn delete_item(state: S, user: Arc<User>, id: Uuid) -> Result<(), ApplicationError> {
                    Ok(())
                }
            },
        );
        assert!(
            delete.contains(
                "responses ((status = 204 , description = \"No content\") , (status = 404 \
                 , description = \"Item not found\" , body = :: wernyx :: http :: ApiErrorResponse))"
            ),
            "{delete}"
        );
        let conflicting = expanded(
            quote!(http(delete = "/items/{id}", conflict = (InUse, Locked))),
            quote! {
                /// Deletes an item.
                async fn delete_item(state: S, user: Arc<User>, id: Uuid) -> Result<(), ApplicationError> {
                    Ok(())
                }
            },
        );
        assert!(
            conflicting.contains(
                "(status = 204 , description = \"No content\") , :: wernyx :: http :: \
                 Conflicts < (InUse , Locked) >)"
            ),
            "{conflicting}"
        );
        assert!(
            delete.contains(
                ":: wernyx :: http :: ValidatedPath (__path) : :: wernyx :: http :: \
                 ValidatedPath < __OperationPath >"
            ),
            "{delete}"
        );
        assert!(
            delete.contains("struct __OperationPath { id : Uuid }"),
            "{delete}"
        );
        assert!(
            delete.contains("delete_item (__state , __user , __path . id)"),
            "{delete}"
        );
        assert!(delete.contains("StatusCode :: NO_CONTENT"), "{delete}");

        let create = expanded(
            quote!(http(post = "/items")),
            quote! {
                async fn create_item(state: S, user: Arc<User>, body: NewItem) -> Result<Item, ApplicationError> {
                    todo!()
                }
            },
        );
        assert!(create.contains("status = 201"), "{create}");
        assert!(create.contains("StatusCode :: CREATED"), "{create}");
        assert!(
            create.contains(":: wernyx :: http :: ValidatedJson < NewItem >"),
            "{create}"
        );
    }

    #[test]
    fn tools_take_the_operation_and_its_documentation() {
        let list = expanded(quote!(http(get = "/items"), mcp), list());
        assert!(
            list.contains(
                ":: wernyx :: mcp :: Tool :: read_only (:: wernyx_resource :: __private :: \
                 module_name (:: core :: module_path ! ()) , \"Lists the user's items.\\n\\n\
                 Filtered by name.\" , state ,"
            ),
            "{list}"
        );
        assert!(
            list.contains("pub fn tool < R : Repository > (state : UseCases < R >) -> :: wernyx :: mcp :: Tool < User >"),
            "{list}"
        );

        let named = expanded(
            quote!(mcp(read, name = "whoami", title = "Who am I")),
            quote! {
                /// The user.
                async fn me(state: S, user: Arc<User>) -> Result<User, ApplicationError> {
                    todo!()
                }
            },
        );
        assert!(named.contains("read_only (\"whoami\""), "{named}");
        assert!(
            named.contains("__input : :: wernyx :: mcp :: NoInput"),
            "{named}"
        );
        assert!(named.contains(". title (\"Who am I\")"), "{named}");
        assert!(!named.contains("fn handler"), "{named}");
    }

    #[test]
    fn write_tools_follow_the_http_method() {
        let delete = expanded(
            quote!(http(delete = "/items/{id}"), mcp),
            quote! {
                /// Deletes an item.
                async fn delete_item(state: S, user: Arc<User>, id: Uuid) -> Result<(), ApplicationError> {
                    Ok(())
                }
            },
        );
        assert!(
            delete.contains(":: wernyx :: mcp :: Tool :: write ("),
            "{delete}"
        );
        assert!(delete.contains(". idempotent ()"), "{delete}");
        assert!(!delete.contains(". additive ()"), "{delete}");
        assert!(
            delete.contains(". map (| () | :: wernyx_resource :: Done { })"),
            "{delete}"
        );

        let create = expanded(
            quote!(http(post = "/items"), mcp(additive)),
            quote! {
                /// Creates an item.
                async fn create_item(state: S, user: Arc<User>, body: NewItem) -> Result<Item, ApplicationError> {
                    todo!()
                }
            },
        );
        assert!(create.contains(". additive ()"), "{create}");
        assert!(!create.contains(". idempotent ()"), "{create}");
    }

    #[test]
    fn path_parameters_are_arguments_named_after_the_route() {
        let update = expanded(
            quote!(http(patch = "/items/{id}"), mcp(idempotent)),
            quote! {
                /// Changes an item.
                pub async fn update_item<R: Repository>(
                    use_cases: UseCases<R>,
                    user: Arc<User>,
                    id: Uuid,
                    changes: ItemChanges,
                ) -> Result<Item, ApplicationError> {
                    todo!()
                }
            },
        );
        // HTTP: the parameters from the path, the input from the body.
        assert!(
            update.contains("pub struct __OperationPath { pub id : Uuid }"),
            "{update}"
        );
        assert!(
            update.contains("# [into_params (parameter_in = Path)]"),
            "{update}"
        );
        assert!(
            update.contains(":: wernyx :: http :: ValidatedJson < ItemChanges >"),
            "{update}"
        );
        assert!(
            update.contains(
                "update_item :: < R > (__state , __user , __path . id , __input) . await ?"
            ),
            "{update}"
        );
        // MCP: one closed object with a field per argument; the input is validated under its
        // own name.
        assert!(
            update.contains(
                "pub struct __OperationInput { pub id : Uuid , pub changes : ItemChanges }"
            ),
            "{update}"
        );
        assert!(
            update.contains(
                "# [serde (crate = \"::wernyx_resource::__private::serde\" , deny_unknown_fields)]"
            ),
            "{update}"
        );
        assert!(
            update.contains(
                ":: wernyx :: validator :: ValidationErrors :: merge (:: core :: result :: \
                 Result :: Ok (()) , \"changes\" , :: wernyx :: validator :: Validate :: \
                 validate (& self . changes) ,)"
            ),
            "{update}"
        );
        assert!(
            update.contains(
                "update_item :: < R > (__state , __user , __input . id , __input . changes) . await"
            ),
            "{update}"
        );
        assert!(update.contains("__input : __OperationInput"), "{update}");
        assert!(!update.contains(". additive ()"), "{update}");
        assert!(update.contains(". idempotent ()"), "{update}");

        // Parameters in any order, with a query string for `get`.
        let nested = expanded(
            quote!(http(get = "/users/{user_id}/items/{id}")),
            quote! {
                async fn get_item(state: S, user: Arc<User>, id: Uuid, query: Fields, user_id: Uuid) -> Result<Item, ApplicationError> {
                    todo!()
                }
            },
        );
        assert!(
            nested.contains("struct __OperationPath { id : Uuid , user_id : Uuid }"),
            "{nested}"
        );
        assert!(nested.contains("ValidatedQuery < Fields >"), "{nested}");
        assert!(
            nested
                .contains("get_item (__state , __user , __path . id , __input , __path . user_id)"),
            "{nested}"
        );
    }

    #[test]
    fn misuse_is_rejected_with_a_reason() {
        let documented = quote! {
            /// Docs.
            async fn op(state: S, user: Arc<User>, input: I) -> Result<O, ApplicationError> { todo!() }
        };
        let cases = [
            (
                quote!(),
                documented.clone(),
                "declare where the operation is exposed",
            ),
            (
                quote!(rest),
                documented.clone(),
                "expected `http(...)` or `mcp`",
            ),
            (
                quote!(http(tag = "X")),
                documented.clone(),
                "declare the method and path",
            ),
            (
                quote!(http(post = "/a", conflict = "Taken")),
                documented.clone(),
                "a conflict is a `ConflictCode` type",
            ),
            (
                quote!(http(post = "/a", conflict = A, conflict = B)),
                documented.clone(),
                "declare the conflicts once, as a tuple",
            ),
            (
                quote!(http(get = "/a", post = "/b")),
                documented.clone(),
                "one HTTP method",
            ),
            (
                quote!(http(get = "items")),
                documented.clone(),
                "starts with `/`",
            ),
            (
                quote!(http(get = "/a", status = 418)),
                documented.clone(),
                "200, 201, 202 or 204",
            ),
            (
                quote!(http(get = "/a", status = 204)),
                documented.clone(),
                "`204` has no body",
            ),
            (
                quote!(http(get = "/a"), mcp(write)),
                documented.clone(),
                "does not change data",
            ),
            (
                quote!(http(get = "/a"), mcp(additive)),
                documented.clone(),
                "by definition",
            ),
            (
                quote!(mcp),
                documented.clone(),
                "`mcp(read)` or `mcp(write)`",
            ),
            (
                quote!(mcp(read, write)),
                documented.clone(),
                "either reads or writes",
            ),
            (
                quote!(mcp(read)),
                quote!(
                    async fn op(s: S, u: Arc<U>) -> Result<O, ApplicationError> {
                        todo!()
                    }
                ),
                "document the operation",
            ),
            (
                quote!(http(get = "/a")),
                quote!(
                    fn op(s: S, u: Arc<U>) -> Result<O, ApplicationError> {
                        todo!()
                    }
                ),
                "`async fn`",
            ),
            (
                quote!(http(get = "/a")),
                quote!(
                    async fn op(s: S, u: User) -> Result<O, ApplicationError> {
                        todo!()
                    }
                ),
                "as `Arc<User>`",
            ),
            (
                quote!(http(get = "/a")),
                quote!(
                    async fn op(s: S) -> Result<O, ApplicationError> {
                        todo!()
                    }
                ),
                "the input is optional",
            ),
            (
                quote!(http(get = "/a")),
                quote!(
                    async fn op(s: S, u: Arc<U>) -> O {
                        todo!()
                    }
                ),
                "returns `Result<Output, ApplicationError>`",
            ),
            (
                quote!(http(get = "/a/{id}")),
                quote!(
                    async fn op(s: S, u: Arc<U>) -> Result<O, ApplicationError> {
                        todo!()
                    }
                ),
                "the route's `{id}` is an argument of the operation named `id`",
            ),
            (
                quote!(http(delete = "/a/{id}")),
                quote!(
                    async fn op(s: S, u: Arc<U>, path: IdRequest) -> Result<(), ApplicationError> {
                        todo!()
                    }
                ),
                "the route's `{id}` is an argument of the operation named `id`",
            ),
            (
                quote!(http(post = "/a")),
                quote!(
                    async fn op(s: S, u: Arc<U>, a: A, b: B) -> Result<O, ApplicationError> {
                        todo!()
                    }
                ),
                "one input besides the route's parameters",
            ),
            (
                quote!(http(patch = "/a/{id}")),
                quote!(
                    async fn op(
                        s: S,
                        u: Arc<U>,
                        id: Uuid,
                        (a, b): (A, B),
                    ) -> Result<O, ApplicationError> {
                        todo!()
                    }
                ),
                "name the input with an identifier",
            ),
            (
                quote!(http(post = "/a", status = 201)),
                quote!(
                    async fn op(s: S, u: Arc<U>) -> Result<(), ApplicationError> {
                        todo!()
                    }
                ),
                "responds `204`",
            ),
        ];
        for (args, item, expected) in cases {
            let message = error(args.clone(), item);
            assert!(message.contains(expected), "{args}: {message}");
        }
    }
}
