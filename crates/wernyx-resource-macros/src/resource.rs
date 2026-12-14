//! `wernyx_resource::resource!`: a resource owned by the user, declared once. It generates the CRUD
//! operations it lists, each as a `#[wernyx_resource::operation]` in its own module, and composes
//! them with the module's custom operations into one router and one set of MCP tools.

use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};
use syn::{
    Attribute, Error, GenericParam, Generics, Ident, LitStr, Path, PathArguments, PathSegment,
    Result, Token, Type, Visibility, braced, bracketed, parenthesized,
    parse::{Parse, ParseStream},
    punctuated::Punctuated,
    visit_mut::{self, VisitMut},
};

pub(crate) fn expand(input: TokenStream) -> Result<TokenStream> {
    let declaration: Declaration = syn::parse2(input)?;
    declaration.expand()
}

/// `vis [singular] Name<R: Bounds>: Item { path: "...", user: User, operations: [...], ... }`.
struct Declaration {
    attrs: Vec<Attribute>,
    vis: Visibility,
    /// One item per user at `path`, with no id: `pub singular Profile<R>: Profile { … }`.
    singular: bool,
    name: Ident,
    generics: Generics,
    /// The repository's type parameter, the only one of `generics`.
    repository: Ident,
    item: Type,
    path: LitStr,
    /// The owner's parent the collection lives in: `"/products/{product_id}"`. `list` and
    /// `create` are under it (`/products/{product_id}/variants`); the item's own operations stay
    /// at `path/{id}`.
    parent: Option<Parent>,
    tag: Option<LitStr>,
    user: Type,
    state: Option<Type>,
    operations: Vec<Operation>,
    custom: Vec<Path>,
}

/// One generated operation: `list(Filters, pagination = Pagination)`, `get`, `create(Input)`,
/// `update(Input)` or `delete`, with an optional doc comment that replaces the default one.
struct Operation {
    docs: Vec<Attribute>,
    kind: Kind,
    span: Span,
    input: Option<Type>,
    pagination: Option<Type>,
    /// `delete(in_use)`: other items may still reference the item, which answers `409 in_use`.
    in_use: bool,
}

/// `parent: "/products/{product_id}"`: the parent's route and its last parameter.
struct Parent {
    path: LitStr,
    /// `product_id`.
    parameter: Ident,
    /// `product`: the parameter without `_id`, for the default texts.
    noun: String,
}

impl Parent {
    fn parse(value: LitStr) -> Result<Self> {
        let text = value.value();
        let usage = || {
            Error::new_spanned(
                &value,
                "the parent's path starts with `/` and ends with its id, its only parameter, \
                 named after it: `\"/products/{product_id}\"`",
            )
        };
        let (prefix, last) = text.rsplit_once('/').ok_or_else(usage)?;
        let parameter = last
            .strip_prefix('{')
            .and_then(|last| last.strip_suffix('}'))
            .ok_or_else(usage)?;
        let noun = parameter.strip_suffix("_id").unwrap_or_default();
        let valid_name = !noun.is_empty()
            && parameter
                .chars()
                .all(|char| char.is_ascii_lowercase() || char.is_ascii_digit() || char == '_')
            && parameter.starts_with(|char: char| char.is_ascii_lowercase());
        if !text.starts_with('/') || prefix.is_empty() || prefix.contains(['{', '}']) || !valid_name
        {
            return Err(usage());
        }
        Ok(Self {
            parameter: Ident::new(parameter, value.span()),
            noun: noun.replace('_', " "),
            path: value,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    List,
    Get,
    Create,
    Update,
    Delete,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::List => "list",
            Kind::Get => "get",
            Kind::Create => "create",
            Kind::Update => "update",
            Kind::Delete => "delete",
        }
    }
}

impl Parse for Declaration {
    fn parse(input: ParseStream) -> Result<Self> {
        let attrs = input.call(Attribute::parse_outer)?;
        let vis: Visibility = input.parse()?;
        let mut name: Ident = input.parse()?;
        let singular = name == "singular" && input.peek(Ident);
        if singular {
            name = input.parse()?;
        }
        let what = if singular { "resource" } else { "collection" };
        let generics: Generics = input.parse()?;
        if generics.where_clause.is_some() {
            return Err(Error::new_spanned(
                &generics.where_clause,
                "write the repository's bounds in the brackets: `Products<R: ProductRepository>`",
            ));
        }
        let repository = repository_parameter(&name, &generics)?;
        input.parse::<Token![:]>()?;
        let item: Type = input.parse()?;
        let content;
        braced!(content in input);
        let mut path = None;
        let mut parent = None;
        let mut tag = None;
        let mut user = None;
        let mut state = None;
        let mut operations = None;
        let mut custom = None;
        while !content.is_empty() {
            let key: Ident = content.parse()?;
            content.parse::<Token![:]>()?;
            let repeated = || Error::new_spanned(&key, format!("`{key}` is declared once"));
            match key.to_string().as_str() {
                "path" => {
                    let value: LitStr = content.parse()?;
                    let text = value.value();
                    if !text.starts_with('/') || text.ends_with('/') || text.contains('{') {
                        return Err(Error::new_spanned(
                            &value,
                            format!(
                                "the {what}'s path starts with `/`, does not end with it and has \
                                 no parameters: `\"{}\"`",
                                if singular { "/me/profile" } else { "/products" }
                            ),
                        ));
                    }
                    if path.replace(value).is_some() {
                        return Err(repeated());
                    }
                }
                "parent" => {
                    if singular {
                        return Err(Error::new_spanned(
                            &key,
                            "a singular resource belongs to the user, not to a parent",
                        ));
                    }
                    if parent.replace(Parent::parse(content.parse()?)?).is_some() {
                        return Err(repeated());
                    }
                }
                "tag" => {
                    if tag.replace(content.parse()?).is_some() {
                        return Err(repeated());
                    }
                }
                "user" => {
                    if user.replace(content.parse()?).is_some() {
                        return Err(repeated());
                    }
                }
                "state" => {
                    if state.replace(content.parse()?).is_some() {
                        return Err(repeated());
                    }
                }
                "operations" => {
                    let list;
                    bracketed!(list in content);
                    let parsed = Punctuated::<Operation, Token![,]>::parse_terminated(&list)?;
                    if operations.replace(parsed).is_some() {
                        return Err(repeated());
                    }
                }
                "custom" => {
                    let list;
                    bracketed!(list in content);
                    let parsed =
                        Punctuated::<Path, Token![,]>::parse_terminated_with(&list, |input| {
                            Path::parse(input)
                        })?;
                    if custom.replace(parsed).is_some() {
                        return Err(repeated());
                    }
                }
                _ => {
                    return Err(Error::new_spanned(
                        &key,
                        "expected `path`, `parent`, `tag`, `user`, `state`, `operations` or \
                         `custom`",
                    ));
                }
            }
            if content.is_empty() {
                break;
            }
            content.parse::<Token![,]>()?;
        }
        let path = path.ok_or_else(|| {
            Error::new_spanned(
                &name,
                format!(
                    "declare the {what}'s path: `path: \"{}\"`",
                    if singular { "/me/profile" } else { "/products" }
                ),
            )
        })?;
        let user = user.ok_or_else(|| {
            Error::new_spanned(
                &name,
                "declare the authenticated user's type: `user: AppUser`",
            )
        })?;
        if let Some(state) = &state
            && !mentions(&quote!(#state), &repository)
        {
            return Err(Error::new_spanned(
                state,
                format!(
                    "the state is generic over the repository, so `router(state)` knows it: \
                     `ProductsState<{repository}>`"
                ),
            ));
        }
        let operations: Vec<Operation> = operations.into_iter().flatten().collect();
        let custom: Vec<Path> = custom.into_iter().flatten().collect();
        for (index, operation) in operations.iter().enumerate() {
            if operations[..index]
                .iter()
                .any(|other| other.kind == operation.kind)
            {
                return Err(Error::new(
                    operation.span,
                    format!("`{}` is listed once", operation.kind.name()),
                ));
            }
        }
        if singular
            && let Some(list) = operations
                .iter()
                .find(|operation| operation.kind == Kind::List)
        {
            return Err(Error::new(
                list.span,
                "a singular resource has one item per user and no `list`",
            ));
        }
        if singular && let Some(delete) = operations.iter().find(|operation| operation.in_use) {
            return Err(Error::new(
                delete.span,
                "a singular resource's `delete` has no `in_use`: nothing else references it",
            ));
        }
        if operations.is_empty() && custom.is_empty() {
            return Err(Error::new_spanned(
                &name,
                "list the generated operations (`operations: [list(...), get, create(...), \
                 update(...), delete]`) or the custom ones (`custom: [...]`)",
            ));
        }
        Ok(Self {
            attrs,
            vis,
            singular,
            name,
            generics,
            repository,
            item,
            path,
            parent,
            tag,
            user,
            state,
            operations,
            custom,
        })
    }
}

/// The resource's only type parameter: its repository.
fn repository_parameter(name: &Ident, generics: &Generics) -> Result<Ident> {
    let mut parameters = generics.params.iter();
    match (parameters.next(), parameters.next()) {
        (Some(GenericParam::Type(parameter)), None) => Ok(parameter.ident.clone()),
        _ => Err(Error::new_spanned(
            if generics.params.is_empty() {
                quote!(#name)
            } else {
                quote!(#generics)
            },
            "the resource has one type parameter, its repository: `Products<R: ProductRepository>`",
        )),
    }
}

impl Parse for Operation {
    fn parse(input: ParseStream) -> Result<Self> {
        let docs = input.call(Attribute::parse_outer)?;
        if let Some(attribute) = docs
            .iter()
            .find(|attribute| !attribute.path().is_ident("doc"))
        {
            return Err(Error::new_spanned(
                attribute,
                "an operation only takes a doc comment, which replaces its default description",
            ));
        }
        let ident: Ident = input.parse()?;
        let kind = match ident.to_string().as_str() {
            "list" => Kind::List,
            "get" => Kind::Get,
            "create" => Kind::Create,
            "update" => Kind::Update,
            "delete" => Kind::Delete,
            _ => {
                return Err(Error::new_spanned(
                    &ident,
                    "expected `list`, `get`, `create`, `update` or `delete`; write other \
                     operations with `#[wernyx_resource::operation]` and list them in `custom`",
                ));
            }
        };
        let mut operation = Self {
            docs,
            kind,
            span: ident.span(),
            input: None,
            pagination: None,
            in_use: false,
        };
        let takes = |what: &str| format!("`{ident}` takes {what}");
        match kind {
            Kind::Get => {
                if input.peek(syn::token::Paren) {
                    return Err(Error::new_spanned(
                        &ident,
                        takes("no input: the path and the user name the item"),
                    ));
                }
            }
            Kind::Delete => {
                if input.peek(syn::token::Paren) {
                    let usage = takes(
                        "no input: the path and the user name the item; `delete(in_use)` \
                         documents that other items may still reference it",
                    );
                    let arguments;
                    parenthesized!(arguments in input);
                    let option: Ident = arguments
                        .parse()
                        .map_err(|_| Error::new_spanned(&ident, &usage))?;
                    if option != "in_use" || !arguments.is_empty() {
                        return Err(Error::new_spanned(&option, usage));
                    }
                    operation.in_use = true;
                }
            }
            Kind::Create | Kind::Update => {
                if !input.peek(syn::token::Paren) {
                    return Err(Error::new_spanned(
                        &ident,
                        takes("its validated input: `create(ProductCreateRequest)`"),
                    ));
                }
                let arguments;
                parenthesized!(arguments in input);
                operation.input = Some(arguments.parse()?);
                if !arguments.is_empty() {
                    return Err(arguments.error(takes("one input type")));
                }
            }
            Kind::List => {
                let usage = "its filters and its keyset: `list(ListProductsFilters, pagination = \
                             ProductPagination)`";
                if !input.peek(syn::token::Paren) {
                    return Err(Error::new_spanned(&ident, takes(usage)));
                }
                let arguments;
                parenthesized!(arguments in input);
                operation.input = Some(arguments.parse()?);
                if arguments.is_empty() {
                    return Err(Error::new_spanned(&ident, takes(usage)));
                }
                arguments.parse::<Token![,]>()?;
                let key: Ident = arguments.parse()?;
                if key != "pagination" {
                    return Err(Error::new_spanned(&key, takes(usage)));
                }
                arguments.parse::<Token![=]>()?;
                operation.pagination = Some(arguments.parse()?);
                if !arguments.is_empty() {
                    return Err(arguments.error(takes(usage)));
                }
            }
        }
        Ok(operation)
    }
}

/// Whether `tokens` contain the identifier `ident`.
fn mentions(tokens: &TokenStream, ident: &Ident) -> bool {
    tokens.clone().into_iter().any(|token| match token {
        proc_macro2::TokenTree::Ident(found) => found == *ident,
        proc_macro2::TokenTree::Group(group) => mentions(&group.stream(), ident),
        _ => false,
    })
}

/// The resource's nouns, for names and default texts: `Products: Product` → `products` and
/// `product`; `ShopItems: ShopItem` → `shop items` and `shop item`.
struct Nouns {
    singular: Vec<String>,
    plural: Vec<String>,
}

impl Nouns {
    fn singular(&self) -> String {
        self.singular.join(" ")
    }

    fn plural(&self) -> String {
        self.plural.join(" ")
    }

    fn singular_snake(&self) -> String {
        self.singular.join("_")
    }

    fn plural_snake(&self) -> String {
        self.plural.join("_")
    }

    /// `a product`, `an item`.
    fn a_singular(&self) -> String {
        with_article(&self.singular())
    }
}

/// `a product`, `an item`.
fn with_article(noun: &str) -> String {
    let article = match noun.chars().next() {
        Some('a' | 'e' | 'i' | 'o' | 'u') => "an",
        _ => "a",
    };
    format!("{article} {noun}")
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// `ShopItem` → `["shop", "item"]`; `HTTPLog` → `["http", "log"]`.
fn words(ident: &str) -> Vec<String> {
    let chars: Vec<char> = ident.chars().collect();
    let mut words = Vec::new();
    let mut current = String::new();
    for (index, &char) in chars.iter().enumerate() {
        if char == '_' {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            continue;
        }
        let previous = index.checked_sub(1).map(|index| chars[index]);
        let next = chars.get(index + 1);
        let starts_word = char.is_uppercase()
            && previous.is_some_and(|previous| {
                previous.is_lowercase()
                    || previous.is_ascii_digit()
                    || (previous.is_uppercase() && next.is_some_and(|next| next.is_lowercase()))
            });
        if starts_word && !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
        current.extend(char.to_lowercase());
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

/// The generated operations live in child modules that import the parent's names with
/// `use super::*`; a path the declaration wrote relative to the parent (`self::…`, `super::…`)
/// gets one more `super`.
struct Relocate;

impl VisitMut for Relocate {
    fn visit_path_mut(&mut self, path: &mut Path) {
        if path.leading_colon.is_none()
            && let Some(first) = path.segments.first_mut()
        {
            if first.ident == "self" {
                first.ident = Ident::new("super", first.ident.span());
            } else if first.ident == "super" {
                let span = first.ident.span();
                path.segments
                    .insert(0, PathSegment::from(Ident::new("super", span)));
            }
        }
        visit_mut::visit_path_mut(self, path);
    }
}

fn relocated(ty: &Type) -> Type {
    let mut ty = ty.clone();
    Relocate.visit_type_mut(&mut ty);
    ty
}

impl Declaration {
    fn nouns(&self) -> Result<Nouns> {
        let Type::Path(item) = &self.item else {
            return Err(Error::new_spanned(
                &self.item,
                "the item is the operations' output, a named type: `Product`",
            ));
        };
        let segment =
            item.path.segments.last().ok_or_else(|| {
                Error::new_spanned(&self.item, "the item is a named type: `Product`")
            })?;
        if segment.ident == self.name {
            return Err(Error::new_spanned(
                &self.name,
                format!(
                    "the resource's name is a type in this module and would hide the item \
                     `{item}`; the operations are named after the item, so name the resource \
                     differently: `{example}`",
                    item = segment.ident,
                    example = if self.singular {
                        format!("{}Resource", segment.ident)
                    } else {
                        format!("{}s", segment.ident)
                    },
                ),
            ));
        }
        let singular = words(&segment.ident.to_string());
        Ok(Nouns {
            // A singular resource has no plural: its texts and its tag use the item's name.
            plural: if self.singular {
                singular.clone()
            } else {
                words(&self.name.to_string())
            },
            singular,
        })
    }

    fn expand(&self) -> Result<TokenStream> {
        let nouns = self.nouns()?;
        let repository = &self.repository;
        let mut modules = Vec::new();
        let mut predicates = Vec::new();
        let mut routes = Vec::new();
        let mut tools = Vec::new();
        for operation in &self.operations {
            let generated = self.operation(operation, &nouns);
            let module = &generated.module;
            routes.push(quote!(let router = #module::__routes::<#repository, _>(router);));
            tools.push(quote!(let tools = #module::__tools::<#repository, _>(tools, state);));
            modules.push(generated.tokens);
            predicates.extend(generated.predicates);
        }
        for path in &self.custom {
            let (module, arguments) = split_arguments(path);
            routes.push(quote!(let router = #module::__routes::<#(#arguments,)* _>(router);));
            tools.push(quote!(let tools = #module::__tools::<#(#arguments,)* _>(tools, state);));
        }
        let Self {
            attrs,
            vis,
            name,
            generics,
            user,
            ..
        } = self;
        let state = match (&self.state, self.singular) {
            (Some(state), _) => quote!(#state),
            (None, false) => quote!(::wernyx_resource::ResourceState<#repository, #user>),
            (None, true) => quote!(::wernyx_resource::SingularState<#repository, #user>),
        };
        let _ = generics;
        let declared = self.declared_bounds(&self.generics);
        let router_doc = format!(
            "The routes of [`{name}`]'s operations, generated and custom, with their OpenAPI."
        );
        let tools_doc = format!(
            "The MCP tools of [`{name}`]'s operations, generated and custom, built from the \
             same state as [`{name}::router`]."
        );
        let endpoints_doc = format!(
            "The routes and the MCP tools of [`{name}`]'s operations, built from one state: \
             what `router.rs` returns."
        );
        Ok(quote! {
            #(#attrs)*
            #vis struct #name;

            impl #name {
                #[doc = #router_doc]
                #vis fn router <#repository> (
                    state: #state,
                ) -> ::wernyx::utoipa_axum::router::OpenApiRouter
                where
                    #declared
                    #state: ::core::clone::Clone + ::core::marker::Send + ::core::marker::Sync + 'static,
                    #(#predicates,)*
                {
                    let router = ::wernyx::utoipa_axum::router::OpenApiRouter::<#state>::new();
                    #(#routes)*
                    router.with_state(state)
                }

                #[doc = #tools_doc]
                #vis fn tools <#repository> (
                    state: &#state,
                ) -> ::wernyx::mcp::Tools<#user>
                where
                    #declared
                    #(#predicates,)*
                {
                    let tools = ::wernyx::mcp::Tools::new();
                    #(#tools)*
                    tools
                }

                #[doc = #endpoints_doc]
                #vis fn endpoints <#repository> (
                    state: #state,
                ) -> ::wernyx::mcp::Endpoints<#user>
                where
                    #declared
                    #state: ::core::clone::Clone + ::core::marker::Send + ::core::marker::Sync + 'static,
                    #(#predicates,)*
                {
                    let tools = Self::tools(&state);
                    ::wernyx::mcp::Endpoints::new(Self::router(state), tools)
                }
            }

            #(#modules)*
        })
    }

    /// The bounds the declaration wrote on the repository (`R: ProductRepository,`), for the
    /// `where` clauses: the generated functions declare their parameter bare, so every bound is in
    /// one place.
    fn declared_bounds(&self, generics: &Generics) -> TokenStream {
        let repository = &self.repository;
        match generics.params.first() {
            Some(GenericParam::Type(parameter)) if !parameter.bounds.is_empty() => {
                let bounds = &parameter.bounds;
                quote!(#repository: #bounds,)
            }
            _ => quote!(),
        }
    }

    fn module_name(&self, kind: Kind, nouns: &Nouns) -> Ident {
        let noun = match kind {
            Kind::List => nouns.plural_snake(),
            _ => nouns.singular_snake(),
        };
        format_ident!("{}_{}", kind.name(), noun, span = self.name.span())
    }

    fn operation(&self, operation: &Operation, nouns: &Nouns) -> Generated {
        let module = self.module_name(operation.kind, nouns);
        let repository = &self.repository;
        let crud = quote!(::wernyx_resource::crud);
        // The module of the operation traits: a collection's or a singular resource's.
        let traits = if self.singular {
            quote!(::wernyx_resource::singular)
        } else {
            crud.clone()
        };
        let tag = self
            .tag
            .clone()
            .unwrap_or_else(|| LitStr::new(&capitalized(&nouns.plural()), self.path.span()));
        let nested = self.parent.is_some();
        let item_path = format!("{}/{{id}}", self.path.value());
        // `list` and `create` are under the parent's route, when there is one.
        let collection = match &self.parent {
            Some(parent) => format!("{}{}", parent.path.value(), self.path.value()),
            None => self.path.value(),
        };
        let singular = nouns.singular();
        let plural = nouns.plural();
        let not_found_text = format!("{} not found", capitalized(&singular));
        let missing =
            format!("A missing {singular} and another user's {singular} both answer `not_found`.");

        // The declaration's types, as the parent module (bounds of `router` and `tools`) and the
        // operation's module (`use super::*`) name them.
        let item = &self.item;
        let input = operation.input.as_ref();
        let pagination = operation.pagination.as_ref();
        let inner_item = relocated(item);
        let inner_user = relocated(&self.user);
        let inner_input = input.map(relocated);
        let inner_pagination = pagination.map(relocated);
        let mut inner_generics = self.generics.clone();
        Relocate.visit_generics_mut(&mut inner_generics);
        let inner_declared = self.declared_bounds(&inner_generics);

        let bounds = |item: &Type,
                      input: Option<&Type>,
                      pagination: Option<&Type>|
         -> Vec<TokenStream> {
            match operation.kind {
                Kind::List if nested => vec![
                    quote!(#repository: #crud::ListIn<Pagination = #pagination> + #crud::Resource<Item = #item>),
                    quote!(<#repository as #crud::ListIn>::Filters: ::core::convert::From<#input>),
                ],
                Kind::Create if nested => vec![
                    quote!(#repository: #crud::CreateIn + #crud::Resource<Item = #item>),
                    quote!(<#repository as #crud::CreateIn>::New: ::core::convert::From<#input>),
                ],
                Kind::List => vec![
                    quote!(#repository: #crud::List<Pagination = #pagination> + #crud::Resource<Item = #item>),
                    quote!(<#repository as #crud::List>::Filters: ::core::convert::From<#input>),
                ],
                Kind::Get => {
                    vec![quote!(#repository: #traits::Get + #crud::Resource<Item = #item>)]
                }
                Kind::Create => vec![
                    quote!(#repository: #traits::Create + #crud::Resource<Item = #item>),
                    quote!(<#repository as #traits::Create>::New: ::core::convert::From<#input>),
                ],
                Kind::Update => vec![
                    quote!(#repository: #traits::Update + #crud::Resource<Item = #item>),
                    quote!(<#repository as #traits::Update>::Changes: ::core::convert::From<#input>),
                ],
                Kind::Delete => {
                    vec![quote!(#repository: #traits::Delete + #crud::Resource<Item = #item>)]
                }
            }
        };
        let predicates = bounds(item, input, pagination);
        let inner_predicates = bounds(&inner_item, inner_input.as_ref(), inner_pagination.as_ref());

        let owner = quote!(::wernyx_resource::Owner::of(&*user));
        let result = |output: TokenStream| quote!(::core::result::Result<#output, ::wernyx::application::ApplicationError>);
        let id = quote!(id: ::wernyx::uuid::Uuid);
        let in_use = operation
            .in_use
            .then(|| quote!(, conflict = ::wernyx_resource::crud::InUse));
        let (mut default_doc, attribute, arguments, output, body) = if self.singular {
            self.singular_operation(
                operation.kind,
                nouns,
                &tag,
                inner_input.as_ref(),
                &inner_item,
            )
        } else if let (Kind::List | Kind::Create, Some(parent)) = (operation.kind, &self.parent) {
            self.nested_operation(
                operation.kind,
                parent,
                nouns,
                &tag,
                &collection,
                inner_input.as_ref(),
                inner_pagination.as_ref(),
                &inner_item,
            )
        } else {
            match operation.kind {
                Kind::List => (
                    format!(
                        "Lists the authenticated user's {plural}.\n\nReturns one page; pass its \
                     `next_cursor` as `after`, with the same filters and order, to get the next \
                     one."
                    ),
                    {
                        let response = format!("Page of owned {plural}");
                        quote!(http(get = #collection, tag = #tag, response = #response), mcp)
                    },
                    quote!(query: ::wernyx::pagination::ListQuery<
                    <#inner_pagination as ::wernyx::pagination::PaginationSpec>::Sort,
                    #inner_input,
                >),
                    result(quote!(::wernyx::pagination::CursorPage<#inner_item>)),
                    quote!(crud.list(#owner, query.page, ::core::convert::From::from(query.filters)).await),
                ),
                Kind::Get => (
                    format!("Returns one of the authenticated user's {plural} by id.\n\n{missing}"),
                    {
                        let response = format!("Owned {singular}");
                        quote!(
                            http(get = #item_path, tag = #tag, response = #response, not_found = #not_found_text),
                            mcp
                        )
                    },
                    id.clone(),
                    result(quote!(#inner_item)),
                    quote!(crud.get(#owner, id).await),
                ),
                Kind::Create => (
                    format!(
                        "Creates {} owned by the authenticated user and returns it with its id.",
                        nouns.a_singular()
                    ),
                    {
                        let response = format!("{} created", capitalized(&singular));
                        quote!(http(post = #collection, tag = #tag, response = #response), mcp(additive))
                    },
                    quote!(request: #inner_input),
                    result(quote!(#inner_item)),
                    quote!(crud.create(#owner, ::core::convert::From::from(request)).await),
                ),
                Kind::Update => (
                    format!(
                        "Changes one of the authenticated user's {plural}.\n\nFields left out keep \
                     their value; repeating the same change has no further effect. Returns the \
                     {singular} after the change. {missing}"
                    ),
                    {
                        let response = format!("{} updated", capitalized(&singular));
                        quote!(
                            http(patch = #item_path, tag = #tag, response = #response, not_found = #not_found_text),
                            mcp(idempotent)
                        )
                    },
                    quote!(#id, changes: #inner_input),
                    result(quote!(#inner_item)),
                    quote!(crud.update(#owner, id, ::core::convert::From::from(changes)).await),
                ),
                Kind::Delete => (
                    format!("Deletes one of the authenticated user's {plural} by id.\n\n{missing}"),
                    {
                        let response = format!("{} deleted", capitalized(&singular));
                        quote!(
                            http(delete = #item_path, tag = #tag, response = #response, not_found = #not_found_text #in_use),
                            mcp
                        )
                    },
                    id.clone(),
                    result(quote!(())),
                    quote!(crud.delete(#owner, id).await),
                ),
            }
        };
        if operation.in_use {
            default_doc.push_str(
                "\n\nAnswers `in_use` while other items still reference it; delete them first.",
            );
        }
        let (use_cases, use_cases_type) = if self.singular {
            (
                quote!(singular),
                quote!(::wernyx_resource::singular::Singular<#repository>),
            )
        } else {
            (
                quote!(crud),
                quote!(::wernyx_resource::crud::Crud<#repository>),
            )
        };
        let docs = if operation.docs.is_empty() {
            let lines = default_doc.lines().map(|line| {
                let line = format!(" {line}");
                quote!(#[doc = #line])
            });
            quote!(#(#lines)*)
        } else {
            let docs = &operation.docs;
            quote!(#(#docs)*)
        };
        let vis = &self.vis;
        let name = &self.name;
        let module_doc = format!(
            "The `{module}` operation of [`{name}`](super::{name}), generated by `resource!`."
        );
        let tokens = quote! {
            #[doc = #module_doc]
            #vis mod #module {
                #[allow(unused_imports)]
                use super::*;

                #docs
                #[::wernyx_resource::operation(#attribute)]
                pub async fn #module <#repository> (
                    #use_cases: #use_cases_type,
                    user: ::std::sync::Arc<#inner_user>,
                    #arguments
                ) -> #output
                where
                    #inner_declared
                    #(#inner_predicates,)*
                {
                    #body
                }
            }
        };
        Generated {
            module,
            tokens,
            predicates,
        }
    }
}

impl Declaration {
    /// The default text, `operation` attribute, arguments, output and body of `list` and
    /// `create` under a parent: the parent's id is in the route, and a missing parent or
    /// another user's answers `not_found`.
    #[allow(clippy::too_many_arguments)]
    fn nested_operation(
        &self,
        kind: Kind,
        parent: &Parent,
        nouns: &Nouns,
        tag: &LitStr,
        collection: &str,
        input: Option<&Type>,
        pagination: Option<&Type>,
        item: &Type,
    ) -> (String, TokenStream, TokenStream, TokenStream, TokenStream) {
        let parameter = &parent.parameter;
        let noun = &parent.noun;
        let a_parent = with_article(noun);
        let not_found = format!("{} not found", capitalized(noun));
        let missing =
            format!("A missing {noun} and another user's {noun} both answer `not_found`.");
        let owner = quote!(::wernyx_resource::Owner::of(&*user));
        let result = |output: TokenStream| quote!(::core::result::Result<#output, ::wernyx::application::ApplicationError>);
        let plural = nouns.plural();
        match kind {
            Kind::List => {
                let response = format!("Page of the {noun}'s {plural}");
                (
                    format!(
                        "Lists the {plural} of {a_parent} of the authenticated user.\n\nReturns \
                         one page; pass its `next_cursor` as `after`, with the same {noun}, \
                         filters and order, to get the next one. {missing}"
                    ),
                    quote!(
                        http(get = #collection, tag = #tag, response = #response, not_found = #not_found),
                        mcp
                    ),
                    quote!(#parameter: ::wernyx::uuid::Uuid, query: ::wernyx::pagination::ListQuery<
                        <#pagination as ::wernyx::pagination::PaginationSpec>::Sort,
                        #input,
                    >),
                    result(quote!(::wernyx::pagination::CursorPage<#item>)),
                    quote!(crud.list_in(#owner, #parameter, query.page, ::core::convert::From::from(query.filters)).await),
                )
            }
            Kind::Create => {
                let response = format!("{} created", capitalized(&nouns.singular()));
                let field = format_ident!("{}", nouns.singular_snake(), span = self.name.span());
                (
                    format!(
                        "Creates {} in {a_parent} of the authenticated user and returns it with \
                         its id.\n\n{missing}",
                        nouns.a_singular()
                    ),
                    quote!(
                        http(post = #collection, tag = #tag, response = #response, not_found = #not_found),
                        mcp(additive)
                    ),
                    quote!(#parameter: ::wernyx::uuid::Uuid, #field: #input),
                    result(quote!(#item)),
                    quote!(crud.create_in(#owner, #parameter, ::core::convert::From::from(#field)).await),
                )
            }
            _ => unreachable!("only `list` and `create` are under the parent"),
        }
    }

    /// The default text, `operation` attribute, arguments, output and body of a singular
    /// resource's operation: at the resource's path, with the user as the only key.
    fn singular_operation(
        &self,
        kind: Kind,
        nouns: &Nouns,
        tag: &LitStr,
        input: Option<&Type>,
        item: &Type,
    ) -> (String, TokenStream, TokenStream, TokenStream, TokenStream) {
        let path = &self.path;
        let singular = nouns.singular();
        let capital = capitalized(&singular);
        let not_found = format!("{capital} not found");
        let none = "Answers `not_found` when they have none.";
        let owner = quote!(::wernyx_resource::Owner::of(&*user));
        let result = |output: TokenStream| quote!(::core::result::Result<#output, ::wernyx::application::ApplicationError>);
        match kind {
            Kind::Get => {
                let response = format!("Owned {singular}");
                (
                    format!("Returns the authenticated user's {singular}.\n\n{none}"),
                    quote!(
                        http(get = #path, tag = #tag, response = #response, not_found = #not_found),
                        mcp
                    ),
                    quote!(),
                    result(quote!(#item)),
                    quote!(singular.get(#owner).await),
                )
            }
            Kind::Create => {
                let response = format!("{capital} created");
                (
                    format!(
                        "Creates the authenticated user's {singular} and returns it.\n\nAnswers \
                         `already_exists` when they already have one."
                    ),
                    quote!(
                        http(post = #path, tag = #tag, response = #response, conflict = ::wernyx_resource::singular::AlreadyExists),
                        mcp(additive)
                    ),
                    quote!(request: #input),
                    result(quote!(#item)),
                    quote!(singular.create(#owner, ::core::convert::From::from(request)).await),
                )
            }
            Kind::Update => {
                let response = format!("{capital} updated");
                (
                    format!(
                        "Changes the authenticated user's {singular}.\n\nFields left out keep their \
                         value; repeating the same change has no further effect. Returns the \
                         {singular} after the change. {none}"
                    ),
                    quote!(
                        http(patch = #path, tag = #tag, response = #response, not_found = #not_found),
                        mcp(idempotent)
                    ),
                    quote!(changes: #input),
                    result(quote!(#item)),
                    quote!(singular.update(#owner, ::core::convert::From::from(changes)).await),
                )
            }
            Kind::Delete => {
                let response = format!("{capital} deleted");
                (
                    format!("Deletes the authenticated user's {singular}.\n\n{none}"),
                    quote!(
                        http(delete = #path, tag = #tag, response = #response, not_found = #not_found),
                        mcp
                    ),
                    quote!(),
                    result(quote!(())),
                    quote!(singular.delete(#owner).await),
                )
            }
            Kind::List => unreachable!("a singular resource has no list; rejected when parsed"),
        }
    }
}

struct Generated {
    module: Ident,
    tokens: TokenStream,
    predicates: Vec<TokenStream>,
}

/// `features::share_product<R>` → (`features::share_product`, `[R]`): the module of a custom
/// operation and the type arguments of its function.
fn split_arguments(path: &Path) -> (Path, Vec<TokenStream>) {
    let mut module = path.clone();
    let mut arguments = Vec::new();
    if let Some(last) = module.segments.last_mut()
        && let PathArguments::AngleBracketed(generic) =
            std::mem::replace(&mut last.arguments, PathArguments::None)
    {
        arguments = generic
            .args
            .iter()
            .map(|argument| quote!(#argument))
            .collect();
    }
    (module, arguments)
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::*;

    fn error(input: TokenStream) -> String {
        match expand(input) {
            Ok(expanded) => panic!("expected an error, got {expanded}"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn names_are_split_into_words() {
        assert_eq!(words("Product"), ["product"]);
        assert_eq!(words("ShopItems"), ["shop", "items"]);
        assert_eq!(words("HTTPLogs"), ["http", "logs"]);
        assert_eq!(words("Ipv4Ranges"), ["ipv4", "ranges"]);
    }

    #[test]
    fn operations_are_named_after_the_resource_and_its_item() {
        let expanded = expand(quote! {
            pub ShopItems<R: Repository>: ShopItem {
                path: "/shop-items",
                user: User,
                operations: [list(Filters, pagination = Pagination), get, create(New), update(Changes), delete],
            }
        })
        .unwrap()
        .to_string();
        for module in [
            "mod list_shop_items",
            "mod get_shop_item",
            "mod create_shop_item",
            "mod update_shop_item",
            "mod delete_shop_item",
        ] {
            assert!(expanded.contains(module), "{module} in {expanded}");
        }
        assert!(expanded.contains("\" Creates a shop item owned by the authenticated user"));
        assert!(expanded.contains("tag = \"Shop items\""));
        assert!(expanded.contains("not_found = \"Shop item not found\""));
        assert!(expanded.contains("http (patch = \"/shop-items/{id}\""));
        assert!(expanded.contains(":: wernyx_resource :: ResourceState < R , User >"));
    }

    #[test]
    fn a_singular_resource_is_named_after_itself_and_has_no_id() {
        let expanded = expand(quote! {
            pub singular Settings<R: Repository>: UserSettings {
                path: "/me/settings",
                user: User,
                operations: [get, create(New), update(Changes), delete],
            }
        })
        .unwrap()
        .to_string();
        for module in [
            "mod get_user_settings",
            "mod create_user_settings",
            "mod update_user_settings",
            "mod delete_user_settings",
        ] {
            assert!(expanded.contains(module), "{module} in {expanded}");
        }
        assert!(!expanded.contains("{id}"), "{expanded}");
        assert!(expanded.contains("http (patch = \"/me/settings\""));
        assert!(expanded.contains("conflict = :: wernyx_resource :: singular :: AlreadyExists"));
        assert!(expanded.contains("tag = \"User settings\""));
        assert!(expanded.contains("\" Returns the authenticated user's user settings.\""));
        assert!(expanded.contains("R : :: wernyx_resource :: singular :: Update"));
        assert!(expanded.contains("singular : :: wernyx_resource :: singular :: Singular < R >"));
        assert!(expanded.contains(":: wernyx_resource :: SingularState < R , User >"));
    }

    #[test]
    fn a_nested_collection_lists_and_creates_under_its_parent() {
        let expanded = expand(quote! {
            pub Variants<R: Repository>: Variant {
                parent: "/products/{product_id}",
                path: "/variants",
                user: User,
                operations: [list(Filters, pagination = Pagination), get, create(New), update(Changes), delete],
            }
        })
        .unwrap()
        .to_string();
        assert!(expanded.contains("http (get = \"/products/{product_id}/variants\""));
        assert!(expanded.contains("http (post = \"/products/{product_id}/variants\""));
        // The item's own operations stay at the collection's path: shallow nesting.
        assert!(expanded.contains("http (get = \"/variants/{id}\""));
        assert!(expanded.contains("http (patch = \"/variants/{id}\""));
        assert!(expanded.contains("http (delete = \"/variants/{id}\""));
        assert!(expanded.contains("not_found = \"Product not found\""));
        assert!(expanded.contains("not_found = \"Variant not found\""));
        assert!(expanded.contains("product_id : :: wernyx :: uuid :: Uuid , variant : New"));
        assert!(expanded.contains(
            "crud . create_in (:: wernyx_resource :: Owner :: of (& * user) , product_id ,"
        ));
        assert!(expanded.contains(
            "crud . list_in (:: wernyx_resource :: Owner :: of (& * user) , product_id ,"
        ));
        assert!(
            expanded
                .contains("R : :: wernyx_resource :: crud :: ListIn < Pagination = Pagination >")
        );
        assert!(expanded.contains("R : :: wernyx_resource :: crud :: CreateIn"));
        assert!(
            expanded.contains("\" Lists the variants of a product of the authenticated user.\"")
        );
        assert!(!expanded.contains("conflict"), "{expanded}");
    }

    #[test]
    fn a_delete_in_use_documents_the_conflict() {
        let expanded = expand(quote! {
            pub Products<R: Repository>: Product {
                path: "/products",
                user: User,
                operations: [delete(in_use)],
            }
        })
        .unwrap()
        .to_string();
        assert!(expanded.contains(
            "not_found = \"Product not found\" , conflict = :: wernyx_resource :: crud :: InUse"
        ));
        assert!(expanded.contains("Answers `in_use` while other items still reference it"));
    }

    #[test]
    fn paths_relative_to_the_declaration_get_one_more_super() {
        let expanded = expand(quote! {
            pub Notes<R: super::Repository>: self::Note {
                path: "/notes",
                user: crate::User,
                operations: [get],
            }
        })
        .unwrap()
        .to_string();
        assert!(expanded.contains("pub async fn get_note < R >"));
        assert!(expanded.contains("where R : super :: super :: Repository ,"));
        assert!(expanded.contains("Result < super :: Note ,"));
        assert!(expanded.contains("Arc < crate :: User >"));
        // The router and the tools stay in the declaration's module.
        assert!(expanded.contains("fn router < R > (state : :: wernyx_resource :: ResourceState < R , crate :: User > ,) -> :: wernyx :: utoipa_axum :: router :: OpenApiRouter where R : super :: Repository ,"));
    }

    #[test]
    fn misuse_is_rejected_with_a_reason() {
        let resource = |operations: TokenStream| {
            error(quote! {
                pub Notes<R>: Note { path: "/notes", user: User, operations: [#operations] }
            })
        };
        assert!(resource(quote!(get(Uuid))).contains("`get` takes no input"));
        assert!(resource(quote!(create)).contains("`create` takes its validated input"));
        assert!(
            resource(quote!(list(Filters))).contains("`list` takes its filters and its keyset")
        );
        assert!(
            resource(quote!(list(Filters, sort = S)))
                .contains("`list` takes its filters and its keyset")
        );
        assert!(resource(quote!(search)).contains("list them in `custom`"));
        assert!(resource(quote!(get, get)).contains("`get` is listed once"));
        assert!(
            resource(quote!(
                #[allow(dead_code)]
                get
            ))
            .contains("only takes a doc comment")
        );

        assert!(
            error(quote!(pub singular Profile<R>: Profile {
                path: "/me/profile", user: User, operations: [get]
            }))
            .contains("would hide the item `Profile`")
        );
        assert!(
            error(quote!(pub singular ProfileResource<R>: Profile {
                path: "/me/profile", user: User, operations: [get, list(F, pagination = P)]
            }))
            .contains("a singular resource has one item per user and no `list`")
        );
        assert!(
            error(quote!(pub singular ProfileResource<R>: Profile {
                path: "/me/{id}", user: User, operations: [get]
            }))
            .contains("the resource's path starts with `/`")
        );
        assert!(resource(quote!(delete(cascade))).contains("`delete(in_use)` documents"));
        assert!(resource(quote!(delete(in_use, x))).contains("`delete(in_use)` documents"));
        let parent = |parent: &str| {
            error(quote!(pub Notes<R>: Note {
                parent: #parent, path: "/notes", user: User, operations: [get]
            }))
        };
        for wrong in [
            "/folders",
            "/folders/{id}",
            "/folders/{folder}",
            "/{folder_id}",
            "/folders/{folder_id}/",
            "folders/{folder_id}",
            "/users/{user_id}/folders/{folder_id}",
            "/folders/{Folder_id}",
        ] {
            assert!(
                parent(wrong).contains("the parent's path starts with `/` and ends with its id"),
                "{wrong}"
            );
        }
        assert!(
            error(quote!(pub singular ProfileResource<R>: Profile {
                parent: "/users/{user_id}", path: "/profile", user: User, operations: [get]
            }))
            .contains("a singular resource belongs to the user, not to a parent")
        );
        assert!(
            error(quote!(pub singular ProfileResource<R>: Profile {
                path: "/me/profile", user: User, operations: [delete(in_use)]
            }))
            .contains("a singular resource's `delete` has no `in_use`")
        );
        assert!(
            error(quote!(pub Notes: Note { path: "/notes", user: User, operations: [get] }))
                .contains("one type parameter, its repository")
        );
        assert!(
            error(quote!(pub Notes<R, S>: Note { path: "/notes", user: User, operations: [get] }))
                .contains("one type parameter, its repository")
        );
        assert!(
            error(quote!(pub Notes<R>: Note { user: User, operations: [get] }))
                .contains("declare the collection's path")
        );
        assert!(
            error(quote!(pub Notes<R>: Note { path: "/notes", operations: [get] }))
                .contains("declare the authenticated user's type")
        );
        assert!(
            error(quote!(pub Notes<R>: Note { path: "/notes/", user: User, operations: [get] }))
                .contains("does not end with it")
        );
        assert!(
            error(
                quote!(pub Notes<R>: Note { path: "/notes/{id}", user: User, operations: [get] })
            )
            .contains("has no parameters")
        );
        assert!(
            error(quote!(pub Notes<R>: Note { path: "/notes", user: User, state: State, operations: [get] }))
                .contains("the state is generic over the repository")
        );
        assert!(
            error(quote!(pub Notes<R>: Note { path: "/notes", user: User }))
                .contains("list the generated operations")
        );
        assert!(
            error(quote!(pub Notes<R>: Note { path: "/notes", user: User, route: "/x", operations: [get] }))
                .contains("expected `path`, `parent`, `tag`, `user`, `state`, `operations` or")
        );
    }
}
