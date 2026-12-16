//! `#[handler]`: the compile-time replacement for miruken-go's reflection over
//! spec-struct parameters and struct tags.

// Library code reports failures with `?` / pattern matching; `unwrap`/`expect` are for tests.
#![warn(clippy::unwrap_used, clippy::expect_used)]
#![warn(clippy::mod_module_files)]

use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{format_ident, quote, quote_spanned, ToTokens};
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::{
    parenthesized, Attribute, Expr, FnArg, GenericArgument, Ident, ImplItem, ImplItemFn, ItemFn,
    ItemImpl, LitStr, Member, PathArguments, ReturnType, Token, Type,
};

/// Turns an annotated `impl` block into a miruken handler.
///
/// See the `miruken` crate docs for the attribute reference.
#[proc_macro_attribute]
pub fn handler(attr: TokenStream, item: TokenStream) -> TokenStream {
    let mut item = syn::parse_macro_input!(item as ItemImpl);
    let mut errors = Errors::default();
    let opts = match syn::parse::Parser::parse2(HandlerOpts::parser, attr.into()) {
        Ok(opts) => opts,
        Err(e) => {
            errors.push(e);
            HandlerOpts::default()
        }
    };
    // Always strip our helper attributes, even on error, so rustc doesn't pile
    // "unknown attribute" errors on top of the real one.
    let methods = collect_methods(&mut item, &mut errors);
    let describe = expand(&opts, &item, &methods, &mut errors);
    match errors.0 {
        Some(err) => {
            let err = err.to_compile_error();
            quote!(#item #err).into()
        }
        None => quote!(#item #describe).into(),
    }
}

#[derive(Default)]
struct Errors(Option<syn::Error>);

impl Errors {
    fn push(&mut self, e: syn::Error) {
        match &mut self.0 {
            Some(existing) => existing.combine(e),
            None => self.0 = Some(e),
        }
    }

    /// Consumes the collected errors, appending `last`, and yields a single error.
    fn finish_with(self, last: syn::Error) -> syn::Error {
        match self.0 {
            Some(mut existing) => {
                existing.combine(last);
                existing
            }
            None => last,
        }
    }
}

// ---------------------------------------------------------------- options

#[derive(Default)]
struct HandlerOpts {
    lifestyle: Option<LifestyleOpt>,
    no_constructor: bool,
    implements: Vec<Type>,
    /// `disposable` / `contextual`: the span of the option, if given.
    disposable: Option<Span>,
    contextual: Option<Span>,
    filters: Vec<FilterArg>,
    /// `filters_from = field`: the handler's `FilterSet` field.
    filters_from: Option<Member>,
    /// `meta(expr)` (repeatable): metadata on every binding.
    meta: Vec<Expr>,
}

impl HandlerOpts {
    fn parser(input: ParseStream) -> syn::Result<Self> {
        let mut opts = HandlerOpts::default();
        let items = Punctuated::<HandlerOpt, Token![,]>::parse_terminated(input)?;
        for item in items {
            match item {
                HandlerOpt::Lifestyle(lifestyle, span) => {
                    if opts.lifestyle.is_some() {
                        return Err(syn::Error::new(span, LIFESTYLE_CONFLICT));
                    }
                    opts.lifestyle = Some(lifestyle)
                }
                HandlerOpt::NoConstructor => opts.no_constructor = true,
                HandlerOpt::Disposable(span) => opts.disposable = Some(span),
                HandlerOpt::Contextual(span) => opts.contextual = Some(span),
                HandlerOpt::Implements(tys) => opts.implements.extend(tys),
                HandlerOpt::Filter(f) => opts.filters.push(*f),
                HandlerOpt::FiltersFrom(field) => {
                    if opts.filters_from.is_some() {
                        return Err(syn::Error::new(
                            field.span(),
                            "`filters_from` given twice; a handler has one `FilterSet` field",
                        ));
                    }
                    opts.filters_from = Some(field)
                }
                HandlerOpt::Meta(m) => opts.meta.push(*m),
            }
        }
        Ok(opts)
    }
}

const LIFESTYLE_CONFLICT: &str =
    "`single`, `scoped`, `rooted` and `lifestyle = ..` are mutually exclusive";

/// An explicit lifestyle option: `single`, `scoped`, `rooted` or `lifestyle = L`.
#[derive(Clone)]
enum LifestyleOpt {
    Single,
    Scoped,
    Rooted,
    /// A `LifestyleProvider` type, created with `Default`.
    Custom(Box<Type>),
}

impl LifestyleOpt {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "single" => Some(LifestyleOpt::Single),
            "scoped" => Some(LifestyleOpt::Scoped),
            "rooted" => Some(LifestyleOpt::Rooted),
            _ => None,
        }
    }
}

enum HandlerOpt {
    Lifestyle(LifestyleOpt, Span),
    NoConstructor,
    Disposable(Span),
    Contextual(Span),
    Implements(Vec<Type>),
    Filter(Box<FilterArg>),
    FiltersFrom(Member),
    Meta(Box<Expr>),
}

impl Parse for HandlerOpt {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let ident: Ident = input.parse()?;
        let name = ident.to_string();
        if let Some(lifestyle) = LifestyleOpt::parse(&name) {
            return Ok(HandlerOpt::Lifestyle(lifestyle, ident.span()));
        }
        match name.as_str() {
            "lifestyle" => {
                input.parse::<Token![=]>()?;
                let ty: Type = input.parse()?;
                Ok(HandlerOpt::Lifestyle(
                    LifestyleOpt::Custom(Box::new(ty)),
                    ident.span(),
                ))
            }
            "no_constructor" => Ok(HandlerOpt::NoConstructor),
            "disposable" => Ok(HandlerOpt::Disposable(ident.span())),
            "contextual" => Ok(HandlerOpt::Contextual(ident.span())),
            "implements" => {
                let content;
                parenthesized!(content in input);
                let tys = Punctuated::<Type, Token![,]>::parse_terminated(&content)?;
                Ok(HandlerOpt::Implements(tys.into_iter().collect()))
            }
            "filter" => {
                let content;
                parenthesized!(content in input);
                Ok(HandlerOpt::Filter(Box::new(content.parse()?)))
            }
            "filters_from" => {
                input.parse::<Token![=]>()?;
                Ok(HandlerOpt::FiltersFrom(input.parse()?))
            }
            "meta" => {
                let content;
                parenthesized!(content in input);
                Ok(HandlerOpt::Meta(Box::new(content.parse()?)))
            }
            _ => Err(syn::Error::new(
                ident.span(),
                "expected `single`, `scoped`, `rooted`, `lifestyle = ..`, `no_constructor`, `disposable`, `contextual`, `implements(..)`, `filter(..)`, `filters_from = ..` or `meta(..)`",
            )),
        }
    }
}

/// `F`, `F, required`, `F, order = 3`, `instance = expr, ..`
struct FilterArg {
    source: FilterSource,
    required: bool,
    order: Option<Expr>,
}

enum FilterSource {
    /// Resolved through the composer: `FilterSpec::of::<F>()`.
    Type(Type),
    /// A configured instance: `FilterSpec::instance(expr)`.
    Instance(Expr),
}

impl Parse for FilterArg {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let source = if input.peek(Ident) && input.peek2(Token![=]) {
            let ident: Ident = input.parse()?;
            if ident != "instance" {
                return Err(syn::Error::new(
                    ident.span(),
                    "expected a filter type or `instance = expr`",
                ));
            }
            input.parse::<Token![=]>()?;
            FilterSource::Instance(input.parse()?)
        } else {
            FilterSource::Type(input.parse()?)
        };
        let mut arg = FilterArg {
            source,
            required: false,
            order: None,
        };
        while input.peek(Token![,]) {
            input.parse::<Token![,]>()?;
            if input.is_empty() {
                break;
            }
            let ident: Ident = input.parse()?;
            match ident.to_string().as_str() {
                "required" => arg.required = true,
                "order" => {
                    input.parse::<Token![=]>()?;
                    arg.order = Some(input.parse()?);
                }
                _ => {
                    return Err(syn::Error::new(
                        ident.span(),
                        "expected `required` or `order = N`",
                    ))
                }
            }
        }
        Ok(arg)
    }
}

impl FilterArg {
    fn spec(&self) -> TokenStream2 {
        let required = self.required.then(|| quote!(.required()));
        let order = self.order.as_ref().map(|o| quote!(.order(#o)));
        match &self.source {
            FilterSource::Type(ty) => {
                quote_spanned!(ty.span()=> ::miruken::FilterSpec::of::<#ty>() #required #order)
            }
            FilterSource::Instance(expr) => {
                quote_spanned!(expr.span()=> ::miruken::FilterSpec::instance(#expr) #required #order)
            }
        }
    }
}

#[derive(Default)]
struct BindingOpts {
    /// `key = ".."` (repeatable on `#[provides]`, `#[creates]` and `#[policy]`): one
    /// binding per key.
    keys: Vec<LitStr>,
    /// `#[maps(to = "..")]` / `#[maps(from = "..")]`: the format constraint.
    format: Option<(&'static str, LitStr)>,
    named: Option<LitStr>,
    lifestyle: Option<LifestyleOpt>,
    strict: bool,
    skip_filters: bool,
    /// `#[provides(any)]`: an open provider.
    open: bool,
    /// `group = ".."` (repeatable): only match callbacks requesting the group.
    groups: Vec<LitStr>,
    /// `meta(k = "v")`, `qualifier = Q`, `for_type = P`, `for_graph = P`,
    /// `constraint = expr`: constraint expressions for the binding.
    constraints: Vec<TokenStream2>,
}

/// The binding constraint options every binding attribute accepts.
const CONSTRAINT_OPTS: &[&str] = &["named", "meta", "qualifier", "constraint"];
/// `for_type` / `for_graph`: only for bindings that provide (`#[provides]`, `#[constructor]`).
const FOR_OPTS: &[&str] = &["for_type", "for_graph"];

/// `meta(k = "v", ..)` as a `Metadata` constraint expression.
fn metadata_constraint(pairs: &[(LitStr, LitStr)]) -> TokenStream2 {
    let with = pairs.iter().map(|(k, v)| quote!(.with(#k, #v)));
    quote!(::miruken::constraint::Metadata::new() #(#with)*)
}

/// A constraint option given as `name = value` (`qualifier`, `for_type`, `for_graph`,
/// `constraint`).
fn constraint_option(name: &str, input: ParseStream) -> syn::Result<TokenStream2> {
    Ok(match name {
        "qualifier" => {
            let ty: Type = input.parse()?;
            quote_spanned!(ty.span()=> ::miruken::constraint::Qualifier::<#ty>::new())
        }
        "for_type" => {
            let ty: Type = input.parse()?;
            quote_spanned!(ty.span()=> ::miruken::constraint::For::<#ty>::new())
        }
        "for_graph" => {
            let ty: Type = input.parse()?;
            quote_spanned!(ty.span()=> ::miruken::constraint::ForGraph::<#ty>::new())
        }
        _ => {
            let expr: Expr = input.parse()?;
            quote_spanned!(expr.span()=> #expr)
        }
    })
}

/// The pairs of `meta(k = "v", ..)` (keys are identifiers or strings).
fn parse_meta_pairs(content: ParseStream) -> syn::Result<Vec<(LitStr, LitStr)>> {
    let mut pairs = Vec::new();
    while !content.is_empty() {
        let key = if content.peek(LitStr) {
            content.parse::<LitStr>()?
        } else {
            let ident: Ident = content.parse()?;
            LitStr::new(&ident.to_string(), ident.span())
        };
        content.parse::<Token![=]>()?;
        pairs.push((key, content.parse()?));
        if content.is_empty() {
            break;
        }
        content.parse::<Token![,]>()?;
    }
    Ok(pairs)
}

impl BindingOpts {
    fn lifestyle(&self) -> Option<TokenStream2> {
        lifestyle(self.lifestyle.as_ref())
    }
}

fn lifestyle(lifestyle: Option<&LifestyleOpt>) -> Option<TokenStream2> {
    match lifestyle? {
        LifestyleOpt::Single => Some(quote!(.single())),
        LifestyleOpt::Scoped => Some(quote!(.scoped())),
        LifestyleOpt::Rooted => Some(quote!(.rooted())),
        LifestyleOpt::Custom(ty) => Some(quote_spanned!(ty.span()=>
            .custom_lifestyle(<#ty as ::core::default::Default>::default())
        )),
    }
}

/// `options` plus the constraint options (and `for_type`/`for_graph` when `provides`).
fn with_constraints<'a>(options: &[&'a str], provides: bool) -> Vec<&'a str> {
    let mut all = options.to_vec();
    all.extend_from_slice(CONSTRAINT_OPTS);
    if provides {
        all.extend_from_slice(FOR_OPTS);
    }
    all
}

fn parse_binding_opts(attr: &Attribute, allowed: &[&str]) -> syn::Result<BindingOpts> {
    let mut opts = BindingOpts::default();
    if matches!(attr.meta, syn::Meta::Path(_)) {
        return Ok(opts);
    }
    attr.parse_nested_meta(|meta| {
        let name = meta.path.get_ident().map_or_default(ToString::to_string);
        if !allowed.contains(&name.as_str()) {
            return Err(meta.error(format!(
                "unsupported option; expected one of: {}",
                allowed.join(", ")
            )));
        }
        match name.as_str() {
            "key" => opts.keys.push(meta.value()?.parse()?),
            "to" | "from" if opts.format.is_some() => {
                return Err(meta.error("a #[maps] method declares one format: `to` or `from`"))
            }
            "to" | "from" => {
                let lit: LitStr = meta.value()?.parse()?;
                let value = lit.value();
                let value = value.trim();
                let inner = value.trim_start_matches('/').trim_end_matches('/').trim();
                if inner.is_empty() && value != "*" {
                    return Err(syn::Error::new(lit.span(), "empty format name"));
                }
                let direction = if name == "to" { "to" } else { "from" };
                opts.format = Some((direction, lit));
            }
            "named" => opts.named = Some(meta.value()?.parse()?),
            "single" | "scoped" | "rooted" | "lifestyle" if opts.lifestyle.is_some() => {
                return Err(meta.error(LIFESTYLE_CONFLICT))
            }
            "single" | "scoped" | "rooted" => opts.lifestyle = LifestyleOpt::parse(&name),
            "lifestyle" => {
                let ty: Type = meta.value()?.parse()?;
                opts.lifestyle = Some(LifestyleOpt::Custom(Box::new(ty)));
            }
            "strict" => opts.strict = true,
            "skip_filters" => opts.skip_filters = true,
            "any" => opts.open = true,
            "group" => opts.groups.push(meta.value()?.parse()?),
            "meta" => {
                let content;
                parenthesized!(content in meta.input);
                let pairs = parse_meta_pairs(&content)?;
                opts.constraints.push(metadata_constraint(&pairs));
            }
            "qualifier" | "for_type" | "for_graph" | "constraint" => {
                let value = meta.value()?;
                opts.constraints.push(constraint_option(&name, value)?);
            }
            other => return Err(meta.error(format!("unsupported option `{other}`"))),
        }
        Ok(())
    })?;
    if opts.open && (!opts.keys.is_empty() || opts.strict) {
        return Err(syn::Error::new(
            attr.span(),
            "`any` (open provider) cannot be combined with `key` or `strict`: it answers every key",
        ));
    }
    Ok(opts)
}

// ---------------------------------------------------------------- methods

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Handles,
    Provides,
    Constructor,
    Init,
    /// `#[policy(P)]`, `#[maps]`, `#[creates]`.
    Policy,
}

/// `#[policy(P)]`, `#[policy(P, key = "..", skip_filters)]`
struct PolicyAttr {
    ty: Type,
    keys: Vec<LitStr>,
    skip_filters: bool,
    groups: Vec<LitStr>,
    named: Option<LitStr>,
    constraints: Vec<TokenStream2>,
}

impl Parse for PolicyAttr {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut attr = PolicyAttr {
            ty: input.parse()?,
            keys: Vec::new(),
            skip_filters: false,
            groups: Vec::new(),
            named: None,
            constraints: Vec::new(),
        };
        while input.peek(Token![,]) {
            input.parse::<Token![,]>()?;
            if input.is_empty() {
                break;
            }
            let ident: Ident = input.parse()?;
            match ident.to_string().as_str() {
                "key" => {
                    input.parse::<Token![=]>()?;
                    attr.keys.push(input.parse()?);
                }
                "skip_filters" => attr.skip_filters = true,
                "group" => {
                    input.parse::<Token![=]>()?;
                    attr.groups.push(input.parse()?);
                }
                "named" => {
                    input.parse::<Token![=]>()?;
                    attr.named = Some(input.parse()?);
                }
                "meta" => {
                    let content;
                    parenthesized!(content in input);
                    let pairs = parse_meta_pairs(&content)?;
                    attr.constraints.push(metadata_constraint(&pairs));
                }
                name @ ("qualifier" | "constraint") => {
                    input.parse::<Token![=]>()?;
                    attr.constraints.push(constraint_option(name, input)?);
                }
                _ => {
                    return Err(syn::Error::new(
                        ident.span(),
                        "unsupported option; expected one of: key, group, skip_filters, named, meta, qualifier, constraint",
                    ))
                }
            }
        }
        Ok(attr)
    }
}

struct MethodInfo {
    ident: Ident,
    role: Role,
    /// The policy type for `Role::Policy`.
    policy: Option<Type>,
    opts: BindingOpts,
    filters: Vec<FilterArg>,
    /// `#[meta(expr)]` (repeatable): metadata on the binding.
    meta: Vec<Expr>,
    params: Vec<ParamInfo>,
    output: ReturnType,
    is_async: bool,
    /// Whether the method takes `&self`. Handles, provides and policy methods may omit it
    /// (an associated function). The handler instance is resolved either way, so the
    /// behaviour (construction, lifestyle, cycle checks) does not depend on it.
    has_receiver: bool,
    span: Span,
}

impl MethodInfo {
    fn await_(&self) -> Option<TokenStream2> {
        self.is_async.then(|| quote!(.await))
    }
}

struct ParamInfo {
    name: String,
    ty: Type,
    key: Option<LitStr>,
    named: Option<LitStr>,
    /// `#[constraint(expr)]` (repeatable): constraints the resolution requires.
    constraints: Vec<Expr>,
    strict: bool,
    resolver: Option<Type>,
    meta: Vec<Expr>,
    span: Span,
}

/// Declares the role attributes as real attribute macros so they also work on free
/// functions. Inside a `#[handler]` impl block they never expand: `#[handler]` strips them
/// first.
macro_rules! role_attribute {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {$(
        $(#[$doc])*
        #[proc_macro_attribute]
        pub fn $name(attr: TokenStream, item: TokenStream) -> TokenStream {
            free_function(stringify!($name), attr.into(), item.into()).into()
        }
    )*};
}

role_attribute! {
    /// Handles messages of the type of the first parameter. On a free function, the
    /// function becomes a handler type of the same name. See `#[handler]`.
    handles,
    /// Provides the returned value. On a free function, the function becomes a handler
    /// type of the same name. See `#[handler]`.
    provides,
    /// Maps its input to its output, or into a `&mut` target parameter.
    /// `#[maps(to = "fmt")]` / `#[maps(from = "fmt")]` declare a format (`miruken::maps`).
    /// On a free function, the function becomes a handler type of the same name. See
    /// `#[handler]`.
    maps,
    /// Creates a new instance. `#[creates(key = "name")]` registers it under a string
    /// key instead of its type, for `Composer::create_key`; `key` may repeat. On a free
    /// function, the function becomes a handler type of the same name. See `#[handler]`.
    creates,
    /// Validates its input. On a free function, the function becomes a handler type of the
    /// same name. See `#[handler]`.
    validates,
    /// A method for a custom policy: `#[policy(MyPolicy)]`. On a free function, the
    /// function becomes a handler type of the same name. See `#[handler]`.
    policy,
}

/// Expands a role attribute on a free function into a handler type of the same name:
///
/// ```ignore
/// #[handles]
/// fn greet(cmd: &Greet) -> String { .. }
/// // becomes
/// #[derive(Default)] struct greet {}
/// #[handler] impl greet { #[handles] fn greet(cmd: &Greet) -> String { .. } }
/// ```
///
/// so every rule of `#[handler]` (injection, filters, lifestyles, discovery) applies
/// unchanged. The struct has braces so that it lives only in the type namespace: a
/// parameter named like the function (`fn prefix() ..` and `prefix: Arc<Prefix>`) is not
/// mistaken for a unit struct pattern. The function itself is still callable as
/// `greet::greet(..)`.
fn free_function(role: &str, attr: TokenStream2, item: TokenStream2) -> TokenStream2 {
    let function = match syn::parse2::<ItemFn>(item.clone()) {
        Ok(function) => function,
        Err(e) => {
            let hint = syn::Error::new(
                e.span(),
                format!(
                    "#[{role}] applies to a free function, or to a method of an impl block \
                     marked #[handler]"
                ),
            )
            .to_compile_error();
            return quote!(#item #hint);
        }
    };
    if let Some(FnArg::Receiver(receiver)) = function.sig.inputs.first() {
        let error = syn::Error::new(
            receiver.span(),
            format!("#[{role}] on a method needs #[handler] on the impl block"),
        )
        .to_compile_error();
        return quote!(#function #error);
    }
    let ItemFn {
        attrs,
        vis,
        sig,
        block,
    } = function;
    let name = &sig.ident;
    let role = format_ident!("{}", role);
    let role = if attr.is_empty() {
        quote!(#[#role])
    } else {
        quote!(#[#role(#attr)])
    };
    quote! {
        #[allow(non_camel_case_types)]
        #[derive(::core::default::Default, ::core::fmt::Debug)]
        #vis struct #name {}

        #[::miruken::handler]
        impl #name {
            #(#attrs)*
            #role
            #vis #sig #block
        }
    }
}

const METHOD_ATTRS: &[&str] = &[
    "handles",
    "provides",
    "policy",
    "maps",
    "creates",
    "validates",
    "constructor",
    "init",
    "filter",
    "skip_filters",
    "meta",
];
const PARAM_ATTRS: &[&str] = &["key", "named", "constraint", "strict", "resolver", "meta"];

fn is_ours(attr: &Attribute, names: &[&str]) -> bool {
    attr.path()
        .get_ident()
        .is_some_and(|i| names.contains(&i.to_string().as_str()))
}

fn collect_methods(item: &mut ItemImpl, errors: &mut Errors) -> Vec<MethodInfo> {
    let mut methods = Vec::new();
    for impl_item in &mut item.items {
        if let ImplItem::Fn(f) = impl_item {
            match collect_method(f) {
                Ok(Some(m)) => methods.push(m),
                Ok(None) => {}
                Err(e) => errors.push(e),
            }
        }
    }
    methods
}

fn collect_method(f: &mut ImplItemFn) -> syn::Result<Option<MethodInfo>> {
    let attrs = std::mem::take(&mut f.attrs);
    let (ours, theirs): (Vec<_>, Vec<_>) =
        attrs.into_iter().partition(|a| is_ours(a, METHOD_ATTRS));
    f.attrs = theirs;
    if ours.is_empty() {
        return Ok(None);
    }

    let mut role: Option<(Role, Span)> = None;
    let mut opts = BindingOpts::default();
    let mut filters = Vec::new();
    let mut meta = Vec::new();
    let mut skip_filters = false;
    let mut policy: Option<Type> = None;
    let mut errors = Errors::default();

    for attr in &ours {
        let Some(ident) = attr.path().get_ident() else {
            errors.push(syn::Error::new(
                attr.span(),
                "expected a simple attribute name",
            ));
            continue;
        };
        let name = ident.to_string();
        let mut set_role = |r: Role| {
            if let Some((_, prev)) = role {
                let mut e = syn::Error::new(attr.span(), "a method can have only one of #[handles], #[provides], #[policy], #[maps], #[creates], #[constructor] or #[init]");
                e.combine(syn::Error::new(prev, "first declared here"));
                Err(e)
            } else {
                role = Some((r, attr.span()));
                Ok(())
            }
        };
        let result = match name.as_str() {
            "handles" => set_role(Role::Handles)
                .and_then(|_| parse_binding_opts(attr, &with_constraints(&["skip_filters"], false)))
                .map(|o| opts = o),
            "provides" => set_role(Role::Provides)
                .and_then(|_| {
                    parse_binding_opts(
                        attr,
                        &with_constraints(
                            &[
                                "any",
                                "key",
                                "single",
                                "scoped",
                                "rooted",
                                "lifestyle",
                                "strict",
                                "skip_filters",
                            ],
                            true,
                        ),
                    )
                })
                .map(|o| opts = o),
            "constructor" => set_role(Role::Constructor)
                .and_then(|_| {
                    parse_binding_opts(
                        attr,
                        &with_constraints(&["single", "scoped", "rooted", "lifestyle"], true),
                    )
                })
                .map(|o| opts = o),
            "policy" => set_role(Role::Policy)
                .and_then(|_| attr.parse_args::<PolicyAttr>())
                .map(|pa| {
                    policy = Some(pa.ty);
                    opts.keys = pa.keys;
                    opts.skip_filters = pa.skip_filters;
                    opts.groups = pa.groups;
                    opts.named = pa.named;
                    opts.constraints = pa.constraints;
                }),
            "maps" => set_role(Role::Policy)
                .and_then(|_| {
                    parse_binding_opts(
                        attr,
                        &with_constraints(&["to", "from", "skip_filters"], false),
                    )
                })
                .map(|o| {
                    policy = Some(syn::parse_quote!(::miruken::Maps));
                    opts = o;
                }),
            "validates" => set_role(Role::Policy)
                .and_then(|_| {
                    parse_binding_opts(attr, &with_constraints(&["group", "skip_filters"], false))
                })
                .map(|o| {
                    policy = Some(syn::parse_quote!(::miruken::validates::Validates));
                    opts = o;
                }),
            "creates" => set_role(Role::Policy)
                .and_then(|_| {
                    parse_binding_opts(attr, &with_constraints(&["key", "skip_filters"], false))
                })
                .map(|o| {
                    policy = Some(syn::parse_quote!(::miruken::Creates));
                    opts = o;
                }),
            "init" => set_role(Role::Init),
            "filter" => attr.parse_args::<FilterArg>().map(|fa| filters.push(fa)),
            "meta" => attr.parse_args::<Expr>().map(|m| meta.push(m)),
            "skip_filters" => {
                skip_filters = true;
                Ok(())
            }
            other => Err(syn::Error::new(
                attr.span(),
                format!("unknown method attribute #[{other}]"),
            )),
        };
        if let Err(e) = result {
            errors.push(e);
        }
    }
    opts.skip_filters |= skip_filters;

    let Some((role, _)) = role else {
        return Err(errors.finish_with(syn::Error::new(
            ours[0].span(),
            "#[filter] / #[skip_filters] / #[meta] require #[handles], #[provides] or a policy attribute on the same method",
        )));
    };
    if (role == Role::Constructor || role == Role::Init)
        && (!filters.is_empty() || opts.skip_filters)
    {
        errors.push(syn::Error::new(
            f.sig.ident.span(),
            "filters apply only to #[handles] and #[provides] methods",
        ));
    }
    if (role == Role::Constructor || role == Role::Init) && !meta.is_empty() {
        errors.push(syn::Error::new(
            f.sig.ident.span(),
            "#[meta] applies only to #[handles], #[provides] and policy methods; use #[handler(meta(..))] for the constructor",
        ));
    }

    let sig = &mut f.sig;
    if !sig.generics.params.is_empty() {
        errors.push(syn::Error::new(
            sig.generics.span(),
            "handler methods cannot be generic: bindings are keyed by concrete types",
        ));
    }

    let mut has_receiver = false;
    let mut receiver_mut = false;
    let mut params = Vec::new();
    for input in &mut sig.inputs {
        match input {
            FnArg::Receiver(r) => {
                has_receiver = true;
                receiver_mut = r.mutability.is_some();
                if r.reference.is_none() {
                    errors.push(syn::Error::new(
                        r.span(),
                        "handler methods take `&self` or no receiver",
                    ));
                }
            }
            FnArg::Typed(pt) => {
                let attrs = std::mem::take(&mut pt.attrs);
                let (ours, theirs): (Vec<_>, Vec<_>) =
                    attrs.into_iter().partition(|a| is_ours(a, PARAM_ATTRS));
                pt.attrs = theirs;
                let name = match &*pt.pat {
                    syn::Pat::Ident(i) => i.ident.to_string(),
                    _ => "_".into(),
                };
                let mut param = ParamInfo {
                    name,
                    ty: (*pt.ty).clone(),
                    key: None,
                    named: None,
                    constraints: Vec::new(),
                    strict: false,
                    resolver: None,
                    meta: Vec::new(),
                    span: pt.span(),
                };
                for attr in ours {
                    let Some(ident) = attr.path().get_ident() else {
                        errors.push(syn::Error::new(
                            attr.span(),
                            "expected a simple attribute name",
                        ));
                        continue;
                    };
                    let name = ident.to_string();
                    let r = match name.as_str() {
                        "key" => attr.parse_args().map(|k| param.key = Some(k)),
                        "named" => attr.parse_args().map(|n| param.named = Some(n)),
                        "constraint" => attr.parse_args().map(|c| param.constraints.push(c)),
                        "strict" => attr.meta.require_path_only().map(|_| param.strict = true),
                        "resolver" => attr.parse_args().map(|t| param.resolver = Some(t)),
                        "meta" => attr.parse_args().map(|m| param.meta.push(m)),
                        other => Err(syn::Error::new(
                            attr.span(),
                            format!("unknown parameter attribute #[{other}]"),
                        )),
                    };
                    if let Err(e) = r {
                        errors.push(e);
                    }
                }
                params.push(param);
            }
        }
    }

    match role {
        Role::Constructor if has_receiver => errors.push(syn::Error::new(
            sig.ident.span(),
            "#[constructor] must be an associated function without `self`",
        )),
        Role::Init if !has_receiver => errors.push(syn::Error::new(
            sig.ident.span(),
            "#[init] needs a `&self` or `&mut self` receiver",
        )),
        Role::Handles | Role::Provides | Role::Policy if receiver_mut => errors.push(syn::Error::new(
            sig.ident.span(),
            "handlers are shared (`Arc<Self>`): use `&self` with interior mutability, or no receiver; only #[init] may take `&mut self`",
        )),
        _ => {}
    }
    if role == Role::Handles && params.is_empty() {
        errors.push(syn::Error::new(
            sig.ident.span(),
            "#[handles] needs the message as its first parameter, e.g. `cmd: &MyCommand`",
        ));
    }

    if let Some(e) = errors.0 {
        return Err(e);
    }
    Ok(Some(MethodInfo {
        ident: sig.ident.clone(),
        role,
        policy,
        opts,
        filters,
        meta,
        params,
        output: sig.output.clone(),
        is_async: sig.asyncness.is_some(),
        has_receiver,
        span: sig.ident.span(),
    }))
}

// ---------------------------------------------------------------- codegen

/// Dependency resolution code for a list of parameters.
#[derive(Default)]
struct Args {
    /// Run once when the descriptor is built (captured by the binding closure).
    setup: Vec<TokenStream2>,
    /// `Arc`s created by `setup`, cloned into each invocation's future.
    captures: Vec<Ident>,
    /// Run on every invocation.
    resolve: Vec<TokenStream2>,
    /// Expressions passed to the method.
    call: Vec<TokenStream2>,
}

/// One resolved dependency: its variable, and the future of its `Result`.
struct Awaited {
    arg: Ident,
    ty: Type,
    span: Span,
    future: TokenStream2,
}

/// Statements that await `deps` and bind each to its variable. Several overlap, as in Go:
/// each is pinned in place, then they are nested as `both(a, both(b, c))`, whose output
/// is `(a, (b, c))`.
fn await_dependencies(deps: &[Awaited]) -> TokenStream2 {
    let (last, rest) = match deps {
        [] => return TokenStream2::new(),
        [Awaited {
            arg,
            ty,
            span,
            future,
        }] => return quote_spanned! {*span=> let #arg: #ty = #future.await?; },
        [rest @ .., last] => (last, rest),
    };
    let pins = deps.iter().map(|d| {
        let (arg, future) = (&d.arg, &d.future);
        quote_spanned!(d.span=> let #arg = ::core::pin::pin!(#future);)
    });
    let last = &last.arg;
    let (mut pattern, mut all) = (quote!(#last), quote!(#last));
    let mut nested = Vec::new();
    for (i, dep) in rest.iter().enumerate().rev() {
        let arg = &dep.arg;
        pattern = quote!((#arg, #pattern));
        all = quote!(::miruken::__private::both(#arg, #all));
        if i > 0 {
            nested.push(quote!(let __rest = ::core::pin::pin!(#all);));
            all = quote!(__rest);
        }
    }
    quote! {
        let #pattern = {
            #(#pins)*
            #(#nested)*
            let __resolved = #all.await?;
            __resolved
        };
    }
}

fn gen_dependencies(params: &[ParamInfo], prefix: &str, args: &mut Args) {
    // Where the dependencies are awaited: at the first one. What doesn't await stays
    // before or after it.
    let mut position = None;
    let mut deps = Vec::new();
    for (i, p) in params.iter().enumerate() {
        let spec = format_ident!("__{}_spec{}", prefix, i);
        let arg = format_ident!("__{}_arg{}", prefix, i);
        let ty = &p.ty;
        if p.resolver.is_none() && is_handle_context(&p.ty) {
            // `&HandleContext`: what the invocation can see (Go's `HandleContext`).
            args.resolve.push(quote_spanned! {ty.span()=>
                let #arg = __inv.context();
            });
            args.call.push(quote!(&#arg));
            continue;
        }
        if let (Type::Reference(r), None) = (&p.ty, &p.resolver) {
            if r.mutability.is_some() {
                // `&mut T`: the target `Composer::map_into` fills in place.
                let elem = &r.elem;
                args.resolve.push(quote_spanned! {ty.span()=>
                    let #arg: &mut #elem = __inv.target::<#elem>()?;
                });
                args.call.push(quote!(#arg));
                continue;
            }
        }
        let name = &p.name;
        let key = p.key.as_ref().map(|k| quote!(.key(#k)));
        let named = p.named.as_ref().map(|n| quote!(.named(#n)));
        let strict = p.strict.then(|| quote!(.strict()));
        let meta = p.meta.iter().map(|m| quote!(.meta(#m)));
        let constraints = p
            .constraints
            .iter()
            .map(|c| quote_spanned!(c.span()=> .constraint(#c)));
        args.setup.push(quote_spanned! {p.span=>
            let #spec = ::std::sync::Arc::new(::miruken::DepSpec::new(#name)
                .for_handler(::core::any::type_name::<Self>()) #key #named #(#constraints)* #strict #(#meta)*);
        });
        args.captures.push(spec.clone());
        if let (Type::Reference(r), None) = (&p.ty, &p.resolver) {
            if r.mutability.is_none() {
                // `&T` after the input: the callback's attachment (e.g. `&Validation`).
                let elem = &r.elem;
                args.resolve.push(quote_spanned! {ty.span()=>
                    let #arg: &#elem = __inv.attachment::<#elem>()?;
                });
                args.call.push(quote!(#arg));
                continue;
            }
        }
        let (span, future) = match &p.resolver {
            Some(resolver) => {
                let res = format_ident!("__{}_resolver{}", prefix, i);
                args.setup.push(quote_spanned! {resolver.span()=>
                    let #res = ::std::sync::Arc::new(<#resolver as ::core::default::Default>::default());
                });
                args.captures.push(res.clone());
                (
                    resolver.span(),
                    quote_spanned! {resolver.span()=>
                        <#resolver as ::miruken::Resolver<#ty>>::resolve(
                            &*#res, __inv.composer(), &*#spec)
                    },
                )
            }
            None => (
                ty.span(),
                quote_spanned! {ty.span()=>
                    <#ty as ::miruken::Dependency>::resolve(__inv.composer(), &*#spec)
                },
            ),
        };
        position.get_or_insert(args.resolve.len());
        deps.push(Awaited {
            arg: arg.clone(),
            ty: ty.clone(),
            span,
            future,
        });
        args.call.push(quote!(#arg));
    }
    if let Some(position) = position {
        args.resolve.insert(position, await_dependencies(&deps));
    }
}

/// `&HandleContext` or `&HandleContext<'_>` (any path ending in `HandleContext`).
fn is_handle_context(ty: &Type) -> bool {
    match ty {
        Type::Reference(r) if r.mutability.is_none() => {
            last_segment(&r.elem).is_some_and(|s| s.ident == "HandleContext")
        }
        Type::Paren(p) => is_handle_context(&p.elem),
        Type::Group(g) => is_handle_context(&g.elem),
        _ => false,
    }
}

fn last_segment(ty: &Type) -> Option<&syn::PathSegment> {
    match ty {
        Type::Path(p) if p.qself.is_none() => p.path.segments.last(),
        Type::Paren(p) => last_segment(&p.elem),
        Type::Group(g) => last_segment(&g.elem),
        _ => None,
    }
}

fn generic_arg(seg: &syn::PathSegment, n: usize) -> Option<&Type> {
    match &seg.arguments {
        PathArguments::AngleBracketed(a) => a
            .args
            .iter()
            .filter_map(|a| match a {
                GenericArgument::Type(t) => Some(t),
                _ => None,
            })
            .nth(n),
        _ => None,
    }
}

/// True when `ty` is `Self` or the impl's own type, optionally wrapped once in
/// `Result<_, E>` or `Option<_>`.
fn constructs_self(ty: &Type, self_ty: &Type) -> bool {
    let is_self = |t: &Type| match last_segment(t) {
        Some(seg) if seg.ident == "Self" && matches!(seg.arguments, PathArguments::None) => true,
        _ => quote!(#t).to_string() == quote!(#self_ty).to_string(),
    };
    match last_segment(ty) {
        Some(seg) if seg.ident == "Result" || seg.ident == "Option" => {
            generic_arg(seg, 0).is_some_and(is_self)
        }
        _ => is_self(ty),
    }
}

/// `Instance`, optionally in `Option`/`Result`: a policy method's erased answer.
fn returns_instance(ty: &Type) -> bool {
    match last_segment(ty) {
        Some(seg) if seg.ident == "Instance" => true,
        Some(seg) if seg.ident == "Option" || seg.ident == "Result" => {
            generic_arg(seg, 0).is_some_and(returns_instance)
        }
        _ => false,
    }
}

fn is_unit(ty: &Type) -> bool {
    matches!(ty, Type::Tuple(t) if t.elems.is_empty())
}

/// A trait object other than `dyn Any` (`&dyn Event` message parameters): its input
/// is cast through a declared `Upcast`.
fn is_trait_object(ty: &Type) -> bool {
    match ty {
        Type::TraitObject(_) => !is_dyn_any(ty),
        Type::Paren(p) => is_trait_object(&p.elem),
        _ => false,
    }
}

fn is_dyn_any(ty: &Type) -> bool {
    match ty {
        Type::TraitObject(t) => t.bounds.iter().any(|b| match b {
            syn::TypeParamBound::Trait(t) => {
                t.path.segments.last().is_some_and(|s| s.ident == "Any")
            }
            _ => false,
        }),
        Type::Paren(p) => is_dyn_any(&p.elem),
        _ => false,
    }
}

/// How a method's return value becomes an `Outcome`, plus the key type it provides.
struct Conversion {
    expr: TokenStream2,
    key: Option<TokenStream2>,
}

struct ConvCtx<'a> {
    role: Role,
    strict: bool,
    /// Open provider: the value is already an `Instance` (or `Vec<Instance>`).
    open: bool,
    /// Statements run on the freshly constructed value (init methods).
    construct: &'a TokenStream2,
    depth: usize,
    /// A policy method: an `Instance` return value is the answer as it is (its key is
    /// left open).
    erased: bool,
}

fn convert(ty: &Type, value: TokenStream2, cx: &mut ConvCtx<'_>) -> syn::Result<Conversion> {
    cx.depth += 1;
    let inner = format_ident!("__v{}", cx.depth);
    if let Some(seg) = last_segment(ty) {
        let name = seg.ident.to_string();
        match name.as_str() {
            "Result" => {
                if let Some(ok) = generic_arg(seg, 0) {
                    let c = convert(ok, quote!(#inner), cx)?;
                    let expr = c.expr;
                    return Ok(Conversion {
                        expr: quote! {
                            match #value {
                                ::core::result::Result::Ok(#inner) => #expr,
                                ::core::result::Result::Err(__e) => ::core::result::Result::Err(::miruken::Error::failed(__e)),
                            }
                        },
                        key: c.key,
                    });
                }
            }
            "Option" => {
                if let Some(some) = generic_arg(seg, 0) {
                    let c = convert(some, quote!(#inner), cx)?;
                    let expr = c.expr;
                    return Ok(Conversion {
                        expr: quote! {
                            match #value {
                                ::core::option::Option::Some(#inner) => #expr,
                                ::core::option::Option::None => ::core::result::Result::Ok(::miruken::Outcome::NotHandled),
                            }
                        },
                        key: c.key,
                    });
                }
            }
            "Effects" => {
                let unit: Type = syn::parse_quote!(());
                let value_ty = generic_arg(seg, 0).unwrap_or(&unit);
                let c = convert(value_ty, quote!(#inner), cx)?;
                let expr = c.expr;
                return Ok(Conversion {
                    expr: quote! {{
                        let (#inner, __effects) = ::miruken::Effects::into_parts(#value);
                        let __handled: ::core::result::Result<::miruken::Outcome, ::miruken::Error> = #expr;
                        match __handled {
                            ::core::result::Result::Ok(__o) if __o.is_handled() => {
                                ::miruken::__private::apply_effects(__inv, __effects).await?;
                                ::core::result::Result::Ok(__o)
                            }
                            __other => __other,
                        }
                    }},
                    key: c.key,
                });
            }
            "Instance" if cx.erased => {
                return Ok(Conversion {
                    expr: quote!(::core::result::Result::Ok(::miruken::Outcome::Value(#value))),
                    key: None,
                });
            }
            "HandleResult" if cx.role == Role::Handles => {
                return Ok(Conversion {
                    expr: quote!(::miruken::HandleResult::into_outcome(#value)),
                    key: None,
                });
            }
            _ => {}
        }
    }

    match cx.role {
        Role::Handles => Ok(if is_unit(ty) {
            Conversion {
                expr: quote!(::core::result::Result::Ok(::miruken::Outcome::Unit)),
                key: None,
            }
        } else {
            Conversion {
                expr: quote!(::core::result::Result::Ok(::miruken::Outcome::Value(::miruken::Instance::new(#value)))),
                key: Some(ty.to_token_stream()),
            }
        }),
        Role::Provides => {
            if is_unit(ty) {
                return Err(syn::Error::new(
                    ty.span(),
                    "#[provides] must return a value",
                ));
            }
            let seg = last_segment(ty);
            let seg_name = seg.map(|s| s.ident.to_string());
            if cx.open {
                let elem_is_instance = seg
                    .and_then(|s| generic_arg(s, 0))
                    .and_then(last_segment)
                    .is_some_and(|s| s.ident == "Instance");
                return match seg_name.as_deref() {
                    Some("Instance") => Ok(Conversion {
                        expr: quote!(::core::result::Result::Ok(::miruken::Outcome::Value(#value))),
                        key: None,
                    }),
                    Some("Vec") if elem_is_instance => Ok(Conversion {
                        expr: quote!(::core::result::Result::Ok(::miruken::Outcome::Many(#value))),
                        key: None,
                    }),
                    _ => Err(syn::Error::new(
                        ty.span(),
                        "an open provider returns `Instance` or `Vec<Instance>` (optionally in Option / Result)",
                    )),
                };
            }
            if !cx.strict {
                if let (Some("Arc"), Some(t)) =
                    (seg_name.as_deref(), seg.and_then(|s| generic_arg(s, 0)))
                {
                    return Ok(Conversion {
                        expr: quote!(::core::result::Result::Ok(::miruken::Outcome::Value(::miruken::Instance::of::<#t>(#value)))),
                        key: Some(t.to_token_stream()),
                    });
                }
                if let (Some("Vec"), Some(elem)) =
                    (seg_name.as_deref(), seg.and_then(|s| generic_arg(s, 0)))
                {
                    let elem_seg = last_segment(elem);
                    if let (Some("Arc"), Some(t)) = (
                        elem_seg.map(|s| s.ident.to_string()).as_deref(),
                        elem_seg.and_then(|s| generic_arg(s, 0)),
                    ) {
                        return Ok(Conversion {
                            expr: quote!(::core::result::Result::Ok(::miruken::Outcome::Many(
                                ::core::iter::IntoIterator::into_iter(#value).map(::miruken::Instance::of::<#t>).collect()))),
                            key: Some(t.to_token_stream()),
                        });
                    }
                    return Ok(Conversion {
                        expr: quote!(::core::result::Result::Ok(::miruken::Outcome::Many(
                            ::core::iter::IntoIterator::into_iter(#value).map(::miruken::Instance::new::<#elem>).collect()))),
                        key: Some(elem.to_token_stream()),
                    });
                }
            }
            Ok(Conversion {
                expr: quote!(::core::result::Result::Ok(::miruken::Outcome::Value(::miruken::Instance::new::<#ty>(#value)))),
                key: Some(ty.to_token_stream()),
            })
        }
        Role::Constructor => {
            let construct = cx.construct;
            Ok(Conversion {
                expr: quote! {{
                    #[allow(unused_mut)]
                    let mut __value: Self = #value;
                    #construct
                    ::core::result::Result::Ok(::miruken::Outcome::Value(::miruken::Instance::new::<Self>(__value)))
                }},
                key: Some(quote!(Self)),
            })
        }
        Role::Init | Role::Policy => Err(syn::Error::new(
            ty.span(),
            "internal error: #[init] and policy methods are converted elsewhere",
        )),
    }
}

/// Statements that run every `#[init]` method against `__value`.
fn gen_inits(inits: &[&MethodInfo], args: &mut Args) -> syn::Result<TokenStream2> {
    let mut stmts = Vec::new();
    for (j, init) in inits.iter().enumerate() {
        let mut init_args = Args::default();
        gen_dependencies(&init.params, &format!("init{j}"), &mut init_args);
        args.setup.extend(init_args.setup);
        args.captures.extend(init_args.captures);
        let resolve = init_args.resolve;
        let call = init_args.call;
        let ident = &init.ident;
        let handle_result = match &init.output {
            ReturnType::Default => quote!(;),
            ReturnType::Type(_, ty) if is_unit(ty) => quote!(;),
            ReturnType::Type(_, ty) if last_segment(ty).is_some_and(|s| s.ident == "Result") => {
                quote!(.map_err(::miruken::Error::failed)?;)
            }
            ReturnType::Type(_, ty) => {
                return Err(syn::Error::new(
                    ty.span(),
                    "#[init] must return () or Result<(), E>",
                ))
            }
        };
        let await_ = init.await_();
        stmts.push(quote_spanned! {init.span=>
            #(#resolve)*
            __value.#ident(#(#call),*) #await_ #handle_result
        });
    }
    Ok(quote!(#(#stmts)*))
}

/// `.named(..)` and `.constraint(..)` calls for a binding's constraint options.
fn constraint_modifiers(opts: &BindingOpts) -> Vec<TokenStream2> {
    let mut mods = Vec::new();
    if let Some(n) = &opts.named {
        mods.push(quote!(.named(#n)));
    }
    if let Some((direction, format)) = &opts.format {
        let direction = format_ident!("{}", direction);
        mods.push(quote_spanned!(format.span()=> .constraint(::miruken::maps::Format::#direction(#format))));
    }
    for c in &opts.constraints {
        mods.push(quote!(.constraint(#c)));
    }
    mods
}

fn binding_modifiers(m: &MethodInfo) -> TokenStream2 {
    let mut mods = Vec::new();
    mods.extend(m.opts.lifestyle());
    if m.opts.strict {
        mods.push(quote!(.strict()));
    }
    if m.opts.skip_filters {
        mods.push(quote!(.skip_filters()));
    }
    mods.extend(constraint_modifiers(&m.opts));
    for g in &m.opts.groups {
        mods.push(quote!(.group(#g)));
    }
    for f in &m.filters {
        let spec = f.spec();
        mods.push(quote!(.filter(#spec)));
    }
    for m in &m.meta {
        mods.push(quote_spanned!(m.span()=> .meta(#m)));
    }
    quote!(#(#mods)*)
}

fn gen_method_binding(m: &MethodInfo, key_opt: Option<&LitStr>) -> syn::Result<TokenStream2> {
    let mut args = Args::default();
    let (policy, key, input);
    // The message of a `#[handles]` method, when it is one concrete type.
    let mut message = None;

    match m.role {
        Role::Handles => {
            let first = &m.params[0];
            let elem =
                match &first.ty {
                    Type::Reference(r) if r.mutability.is_none() => &*r.elem,
                    other => return Err(syn::Error::new(
                        other.span(),
                        "the message parameter must be a shared reference, e.g. `cmd: &MyCommand`",
                    )),
                };
            policy = quote!(::miruken::PolicyRef::of::<::miruken::Handles>());
            if is_dyn_any(elem) {
                key = quote!(::miruken::Key::Any);
                input = quote!(let __input = __inv.input_any()?;);
            } else if is_trait_object(elem) {
                key = quote_spanned!(elem.span()=> ::miruken::Key::of::<#elem>());
                input = quote!(let __input = __inv.input_dyn::<#elem>()?;);
            } else {
                key = quote_spanned!(elem.span()=> ::miruken::Key::of::<#elem>());
                input = quote!(let __input = __inv.input::<#elem>()?;);
                message = Some(elem);
            }
            args.call.push(quote!(__input));
            gen_dependencies(&m.params[1..], "m", &mut args);
        }
        Role::Provides if m.opts.open => {
            let is_key_ref = m.params.first().is_some_and(|p| {
                matches!(&p.ty, Type::Reference(r)
                    if r.mutability.is_none() && last_segment(&r.elem).is_some_and(|s| s.ident == "Key"))
            });
            if !is_key_ref {
                return Err(syn::Error::new(
                    m.params.first().map_or(m.span, |p| p.span),
                    "an open provider takes the requested key first, e.g. `key: &Key`",
                ));
            }
            policy = quote!(::miruken::PolicyRef::of::<::miruken::Provides>());
            key = quote!(::miruken::Key::Any);
            input = quote!(let __key: &::miruken::Key = __inv.callback().key(););
            args.call.push(quote!(__key));
            gen_dependencies(&m.params[1..], "m", &mut args);
        }
        Role::Provides => {
            policy = quote!(::miruken::PolicyRef::of::<::miruken::Provides>());
            key = TokenStream2::new(); // filled from the return type below
            input = TokenStream2::new();
            gen_dependencies(&m.params, "m", &mut args);
        }
        Role::Constructor | Role::Init | Role::Policy => {
            return Err(syn::Error::new(
                m.span,
                "internal error: only #[handles] and #[provides] methods are generated here",
            ))
        }
    }

    let ReturnType::Type(_, out_ty) = &m.output else {
        if m.role == Role::Provides {
            return Err(syn::Error::new(m.span, "#[provides] must return a value"));
        }
        let binding = finish_method(
            m,
            &policy,
            &key,
            &input,
            &args,
            quote!(::core::result::Result::Ok(::miruken::Outcome::Unit)),
            true,
        );
        return Ok(with_schema(binding, message, None));
    };

    let empty = TokenStream2::new();
    let mut cx = ConvCtx {
        role: m.role,
        strict: m.opts.strict,
        open: m.opts.open,
        construct: &empty,
        depth: 0,
        erased: false,
    };
    let conv = convert(out_ty, quote!(__out), &mut cx)?;
    let response = conv.key.clone();
    let key = match (m.role, key_opt, conv.key) {
        (Role::Provides, Some(k), _) => quote!(::miruken::Key::name(#k)),
        (Role::Provides, None, Some(t)) => {
            quote_spanned!(out_ty.span()=> ::miruken::Key::of::<#t>())
        }
        _ => key,
    };
    let binding = finish_method(m, &policy, &key, &input, &args, conv.expr, is_unit(out_ty));
    Ok(with_schema(binding, message, response))
}

/// Attaches the schemas of a `#[handles]` binding's `message` and `response`, under the
/// library's `openapi` feature (`__message_schema!` is just the binding without it).
fn with_schema(
    binding: TokenStream2,
    message: Option<&Type>,
    response: Option<TokenStream2>,
) -> TokenStream2 {
    let Some(message) = message else {
        return binding;
    };
    let response = response.map(|response| quote!(, #response));
    quote!(::miruken::__message_schema!(#binding, #message #response))
}

/// A `#[policy(P)]` method. Its shape (input? output?) is checked against `P`'s
/// variance at compile time; the key and conversion follow the variance: covariant
/// policies key by the provided type (like `#[provides]`), the others by the whole
/// return type (like `#[handles]` requests).
fn gen_policy_binding(m: &MethodInfo, key_opt: Option<&LitStr>) -> syn::Result<TokenStream2> {
    let Some(p) = m.policy.as_ref() else {
        return Err(syn::Error::new(
            m.span,
            "internal error: a policy method without a policy",
        ));
    };
    let mut args = Args::default();
    let first_ref = m.params.first().and_then(|p| match &p.ty {
        _ if is_handle_context(&p.ty) => None,
        Type::Reference(r) if r.mutability.is_none() => Some(&*r.elem),
        _ => None,
    });
    let (in_key, input) = match first_ref {
        Some(elem) if is_dyn_any(elem) => (
            quote!(::core::option::Option::Some(::miruken::Key::Any)),
            quote!(let __input = __inv.input_any()?;),
        ),
        Some(elem) if is_trait_object(elem) => (
            quote_spanned!(elem.span()=> ::core::option::Option::Some(::miruken::Key::of::<#elem>())),
            quote!(let __input = __inv.input_dyn::<#elem>()?;),
        ),
        Some(elem) => (
            quote_spanned!(elem.span()=> ::core::option::Option::Some(::miruken::Key::of::<#elem>())),
            quote!(let __input = __inv.input::<#elem>()?;),
        ),
        None => (quote!(::core::option::Option::None), TokenStream2::new()),
    };
    let has_input = first_ref.is_some();
    if has_input {
        args.call.push(quote!(__input));
        gen_dependencies(&m.params[1..], "m", &mut args);
    } else {
        gen_dependencies(&m.params, "m", &mut args);
    }

    let none = quote!(::core::option::Option::None);
    let out_ty = match &m.output {
        ReturnType::Type(_, ty) if !is_unit(ty) => Some(&**ty),
        _ => None,
    };
    let empty = TokenStream2::new();
    let (conv, out_co, out_req, has_output) = match out_ty {
        None => (
            quote!(::core::result::Result::Ok(::miruken::Outcome::Unit)),
            none.clone(),
            none.clone(),
            false,
        ),
        Some(ty) => {
            let mut cx = ConvCtx {
                role: Role::Handles,
                strict: false,
                open: false,
                construct: &empty,
                depth: 0,
                erased: true,
            };
            let req = convert(ty, quote!(__out), &mut cx)?;
            let has_output = req.key.is_some() || returns_instance(ty);
            let mut cx = ConvCtx {
                role: Role::Provides,
                strict: false,
                open: false,
                construct: &empty,
                depth: 0,
                erased: true,
            };
            let co = if has_output {
                Some(convert(ty, quote!(__out), &mut cx)?)
            } else {
                None
            };
            let key_of = |k: Option<TokenStream2>| match (key_opt, k) {
                (Some(name), _) => {
                    quote!(::core::option::Option::Some(::miruken::Key::name(#name)))
                }
                (None, Some(t)) => {
                    quote_spanned!(ty.span()=> ::core::option::Option::Some(::miruken::Key::of::<#t>()))
                }
                (None, None) => quote!(::core::option::Option::None),
            };
            let out_req = key_of(req.key);
            let (co_expr, out_co) = match co {
                Some(co) => (co.expr, key_of(co.key)),
                None => (req.expr.clone(), none.clone()),
            };
            let req_expr = req.expr;
            let conv = quote! {
                if <#p as ::miruken::Policy>::VARIANCE == ::miruken::Variance::Covariant {
                    #co_expr
                } else {
                    #req_expr
                }
            };
            (conv, out_co, out_req, has_output)
        }
    };
    // A `&mut T` parameter (the target `map_into` fills) gives the output key of a
    // method that returns no value.
    let target = m
        .params
        .iter()
        .skip(usize::from(has_input))
        .find_map(|p| match &p.ty {
            Type::Reference(r) if r.mutability.is_some() && p.resolver.is_none() => Some(&*r.elem),
            _ => None,
        });
    let (out_co, out_req, has_output) = match target {
        Some(t) if !has_output => {
            let k = match key_opt {
                Some(name) => {
                    quote!(::core::option::Option::Some(::miruken::Key::name(#name)))
                }
                None => {
                    quote_spanned!(t.span()=> ::core::option::Option::Some(::miruken::Key::of::<#t>()))
                }
            };
            (k.clone(), k, true)
        }
        _ => (out_co, out_req, has_output),
    };
    let policy = quote_spanned!(p.span()=> ::miruken::PolicyRef::of::<#p>());
    let key = quote! {{
        const _: () = ::miruken::__private::check_shape::<#p>(#has_input, #has_output);
        let __output = if <#p as ::miruken::Policy>::VARIANCE == ::miruken::Variance::Covariant {
            #out_co
        } else {
            #out_req
        };
        // `check_shape` guarantees the parts this policy's variance uses are present.
        ::miruken::__private::policy_key::<#p>(
            ::core::option::Option::unwrap_or(#in_key, ::miruken::Key::Any),
            ::core::option::Option::unwrap_or(__output, ::miruken::Key::Any),
        )
    }};
    Ok(finish_method(
        m,
        &policy,
        &key,
        &input,
        &args,
        conv,
        out_ty.is_none(),
    ))
}

fn finish_method(
    m: &MethodInfo,
    policy: &TokenStream2,
    key: &TokenStream2,
    input: &TokenStream2,
    args: &Args,
    conv: TokenStream2,
    unit: bool,
) -> TokenStream2 {
    let ident = &m.ident;
    let name = ident.to_string();
    let resolve = &args.resolve;
    let call = &args.call;
    let await_ = m.await_();
    let mods = binding_modifiers(m);
    // The handler is resolved even without `&self` (see `MethodInfo::has_receiver`).
    let callee = if m.has_receiver {
        quote!(__this.#ident)
    } else {
        quote!(Self::#ident)
    };
    let call = if unit {
        quote!(#callee(#(#call),*) #await_;)
    } else {
        quote!(let __out = #callee(#(#call),*) #await_;)
    };
    let body = quote! {
        let __this = __inv.handler::<Self>().await?;
        #input
        #(#resolve)*
        #call
    };
    let binding = gen_binding(policy, key, &name, args, body, conv);
    quote_spanned! {m.span=> #binding #mods }
}

/// `Binding::new(..)` whose invoker clones the captured setup state into a boxed
/// future running `body` and then evaluating `conv` (the `Outcome`).
fn gen_binding(
    policy: &TokenStream2,
    key: &TokenStream2,
    name: &str,
    args: &Args,
    body: TokenStream2,
    conv: TokenStream2,
) -> TokenStream2 {
    let setup = &args.setup;
    let captures = &args.captures;
    quote! {
        {
            #(#setup)*
            ::miruken::Binding::new(#policy, #key, #name, move |__inv| {
                #(let #captures = ::std::sync::Arc::clone(&#captures);)*
                ::miruken::__private::boxed(async move {
                    #body
                    let __outcome: ::core::result::Result<::miruken::Outcome, ::miruken::Error> = #conv;
                    __outcome
                })
            })
        }
    }
}

fn gen_constructor(
    opts: &HandlerOpts,
    self_ty: &Type,
    ctor: Option<&MethodInfo>,
    inits: &[&MethodInfo],
) -> syn::Result<TokenStream2> {
    let mut args = Args::default();
    let construct = gen_inits(inits, &mut args)?;
    let mut ctor_args = Args::default();
    let (call, out_ty, lifestyle) = match ctor {
        Some(c) => {
            gen_dependencies(&c.params, "ctor", &mut ctor_args);
            let ident = &c.ident;
            let call = &ctor_args.call;
            let await_ = c.await_();
            let out_ty = match &c.output {
                ReturnType::Type(_, ty) => (**ty).clone(),
                ReturnType::Default => {
                    return Err(syn::Error::new(
                        c.span,
                        "#[constructor] must return Self (or Result<Self, E> / Option<Self>)",
                    ))
                }
            };
            if !constructs_self(&out_ty, self_ty) {
                return Err(syn::Error::new(
                    out_ty.span(),
                    "#[constructor] must return Self (or Result<Self, E> / Option<Self>)",
                ));
            }
            if opts.lifestyle.is_some() && c.opts.lifestyle.is_some() {
                return Err(syn::Error::new(
                    c.span,
                    "lifestyle given on both #[handler(..)] and #[constructor(..)]; keep one",
                ));
            }
            let lifestyle = lifestyle(opts.lifestyle.as_ref().or(c.opts.lifestyle.as_ref()));
            (quote!(Self::#ident(#(#call),*) #await_), out_ty, lifestyle)
        }
        None => (
            quote_spanned!(self_ty.span()=> <Self as ::core::default::Default>::default()),
            syn::parse_quote!(Self),
            lifestyle(opts.lifestyle.as_ref()),
        ),
    };
    let mut cx = ConvCtx {
        role: Role::Constructor,
        strict: false,
        open: false,
        construct: &construct,
        depth: 0,
        erased: false,
    };
    let conv = convert(&out_ty, quote!(__out), &mut cx)?;
    let resolve = &ctor_args.resolve;
    ctor_args.setup.extend(args.setup);
    ctor_args.captures.extend(args.captures);
    let body = quote! {
        #(#resolve)*
        let __out = #call;
    };
    let binding = gen_binding(
        &quote!(::miruken::PolicyRef::of::<::miruken::Provides>()),
        &quote!(::miruken::Key::of::<Self>()),
        "constructor",
        &ctor_args,
        body,
        conv.expr,
    );
    let constraints = ctor
        .map(|c| constraint_modifiers(&c.opts))
        .unwrap_or_default();
    Ok(quote! {
        #binding
        .kind(::miruken::BindingKind::Constructor)
        #lifestyle
        #(#constraints)*
    })
}

fn expand(
    opts: &HandlerOpts,
    item: &ItemImpl,
    methods: &[MethodInfo],
    errors: &mut Errors,
) -> TokenStream2 {
    if let Some((_, path, _)) = &item.trait_ {
        errors.push(syn::Error::new(
            path.span(),
            "#[handler] goes on an inherent impl block, not a trait impl",
        ));
        return TokenStream2::new();
    }
    if !item.generics.params.is_empty() {
        errors.push(syn::Error::new(
            item.generics.span(),
            "#[handler] types cannot be generic",
        ));
        return TokenStream2::new();
    }
    let self_ty = &item.self_ty;

    let ctors: Vec<_> = methods
        .iter()
        .filter(|m| m.role == Role::Constructor)
        .collect();
    let inits: Vec<_> = methods.iter().filter(|m| m.role == Role::Init).collect();
    if ctors.len() > 1 {
        errors.push(syn::Error::new(
            ctors[1].span,
            "only one #[constructor] is allowed",
        ));
    }
    if opts.no_constructor {
        if let Some(c) = ctors.first() {
            errors.push(syn::Error::new(
                c.span,
                "handler has both #[constructor] and `no_constructor`",
            ));
        }
        if let Some(i) = inits.first() {
            errors.push(syn::Error::new(i.span, "#[init] requires a constructor"));
        }
        if let Some(t) = opts.implements.first() {
            errors.push(syn::Error::new(
                t.span(),
                "`implements` requires a constructor (remove `no_constructor`)",
            ));
        }
        for (span, name) in [
            (opts.disposable, "disposable"),
            (opts.contextual, "contextual"),
        ] {
            if let Some(span) = span {
                errors.push(syn::Error::new(
                    span,
                    format!("`{name}` requires a constructor (remove `no_constructor`)"),
                ));
            }
        }
    }

    let mut bindings = Vec::new();
    for m in methods {
        if matches!(m.role, Role::Handles | Role::Provides | Role::Policy) {
            // One binding per key (`#[creates(key = "a", key = "b")]`), or one unkeyed.
            let keys: Vec<Option<&LitStr>> = if m.opts.keys.is_empty() {
                vec![None]
            } else {
                m.opts.keys.iter().map(Some).collect()
            };
            for key in keys {
                let binding = if m.role == Role::Policy {
                    gen_policy_binding(m, key)
                } else {
                    gen_method_binding(m, key)
                };
                match binding {
                    Ok(b) => bindings.push(b),
                    Err(e) => {
                        errors.push(e);
                        break;
                    }
                }
            }
        }
    }
    if !opts.no_constructor {
        match gen_constructor(opts, self_ty, ctors.first().copied(), &inits) {
            Ok(mut b) => {
                if let Some(span) = opts.disposable {
                    b = quote_spanned!(span=> #b .disposable::<Self>());
                }
                if let Some(span) = opts.contextual {
                    b = quote_spanned!(span=> #b .contextual::<Self>());
                }
                bindings.push(b)
            }
            Err(e) => errors.push(e),
        }
        // `disposable` and `contextual` also expose the handler as that trait object.
        let mut implements = opts.implements.clone();
        if let Some(span) = opts.disposable {
            implements.push(syn::parse_quote_spanned!(span=> dyn ::miruken::Disposable));
        }
        if let Some(span) = opts.contextual {
            implements.push(syn::parse_quote_spanned!(span=> dyn ::miruken::Contextual));
        }
        for ty in &implements {
            let binding = gen_binding(
                &quote!(::miruken::PolicyRef::of::<::miruken::Provides>()),
                &quote_spanned!(ty.span()=> ::miruken::Key::of::<#ty>()),
                "implements",
                &Args::default(),
                quote_spanned! {ty.span()=>
                    let __this: ::std::sync::Arc<#ty> = __inv.handler::<Self>().await?;
                },
                quote!(::core::result::Result::Ok(::miruken::Outcome::Value(::miruken::Instance::of::<#ty>(__this)))),
            );
            // Each `implements` binding answers like the constructor: same constraints.
            let constraints = ctors
                .first()
                .map(|c| constraint_modifiers(&c.opts))
                .unwrap_or_default();
            bindings
                .push(quote!(#binding .kind(::miruken::BindingKind::Implements) #(#constraints)*));
        }
    }

    let filters = opts.filters.iter().map(|f| {
        let spec = f.spec();
        quote!(.filter(#spec))
    });

    let filters_from = opts.filters_from.as_ref().map(
        |field| quote_spanned!(field.span()=> .filters_from::<Self>(|__handler| &__handler.#field)),
    );

    let meta = opts
        .meta
        .iter()
        .map(|m| quote_spanned!(m.span()=> .meta(#m)));

    quote! {
        impl ::miruken::Describe for #self_ty {
            fn describe() -> ::miruken::HandlerDescriptor {
                ::miruken::HandlerDescriptor::new::<Self>()
                    #(#filters)*
                    #filters_from
                    #(#meta)*
                    #(.binding(#bindings))*
            }
        }
        ::miruken::__register!(#self_ty);
    }
}

/// Implements `miruken::Options` for a struct, merging field by field like Go's
/// `MergeOptions`:
///
/// - `Option<T>`: filled when `None`;
/// - `Vec<T>`: appends the other's items;
/// - `#[options(nested)]`: merged with the field type's own `Options` impl;
/// - `#[options(skip)]`: left alone;
/// - anything else: filled when it equals its `Default` (needs `PartialEq + Default`).
///
/// The struct itself must be `Clone + Default`.
/// Implements `miruken::Implements` for a type: `#[implements(dyn Trait, ..)]` lists
/// the trait objects it can be used as, each an `Upcast`. Register them with
/// `Setup::implements::<T>()` (or `Setup::discover()`).
#[proc_macro_derive(Implements, attributes(implements))]
pub fn derive_implements(item: TokenStream) -> TokenStream {
    match derive_implements_impl(item.into()) {
        Ok(tokens) => tokens.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

fn derive_implements_impl(item: TokenStream2) -> syn::Result<TokenStream2> {
    let input: syn::DeriveInput = syn::parse2(item)?;
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new(
            input.generics.span(),
            "#[derive(Implements)] types cannot be generic",
        ));
    }
    let mut targets: Vec<Type> = Vec::new();
    for attr in input
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("implements"))
    {
        let tys = attr.parse_args_with(Punctuated::<Type, Token![,]>::parse_terminated)?;
        targets.extend(tys);
    }
    if targets.is_empty() {
        return Err(syn::Error::new(
            input.ident.span(),
            "#[derive(Implements)] needs `#[implements(dyn Trait, ..)]`",
        ));
    }
    let ident = &input.ident;
    let upcasts = targets
        .iter()
        .map(|ty| quote_spanned!(ty.span()=> ::miruken::Upcast::new::<Self, #ty>(|c| c, |c| c)));
    Ok(quote! {
        #[automatically_derived]
        impl ::miruken::Implements for #ident {
            fn upcasts() -> ::std::vec::Vec<::miruken::Upcast> {
                ::std::vec![#(#upcasts),*]
            }
        }
        ::miruken::__register_upcasts!(#ident);
    })
}

#[proc_macro_derive(Options, attributes(options))]
pub fn derive_options(item: TokenStream) -> TokenStream {
    match derive_options_impl(item.into()) {
        Ok(tokens) => tokens.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

enum MergeRule {
    Fill,
    Append,
    Nested,
    Skip,
    Default,
}

fn merge_rule(field: &syn::Field) -> syn::Result<MergeRule> {
    let mut rule = None;
    for attr in field.attrs.iter().filter(|a| a.path().is_ident("options")) {
        attr.parse_nested_meta(|meta| {
            let r = if meta.path.is_ident("nested") {
                MergeRule::Nested
            } else if meta.path.is_ident("skip") {
                MergeRule::Skip
            } else {
                return Err(meta.error("expected `nested` or `skip`"));
            };
            if rule.replace(r).is_some() {
                return Err(meta.error("only one of `nested` and `skip` is allowed"));
            }
            Ok(())
        })?;
    }
    if let Some(rule) = rule {
        return Ok(rule);
    }
    Ok(match last_segment(&field.ty).map(|s| s.ident.to_string()) {
        Some(name) if name == "Option" => MergeRule::Fill,
        Some(name) if name == "Vec" => MergeRule::Append,
        _ => MergeRule::Default,
    })
}

fn derive_options_impl(item: TokenStream2) -> syn::Result<TokenStream2> {
    let input: syn::DeriveInput = syn::parse2(item)?;
    let syn::Data::Struct(data) = &input.data else {
        return Err(syn::Error::new(
            input.ident.span(),
            "#[derive(Options)] needs a struct",
        ));
    };
    let mut merges = Vec::new();
    for (i, field) in data.fields.iter().enumerate() {
        let member = match &field.ident {
            Some(ident) => syn::Member::Named(ident.clone()),
            None => syn::Member::Unnamed(syn::Index::from(i)),
        };
        let ty = &field.ty;
        merges.push(match merge_rule(field)? {
            MergeRule::Fill => quote_spanned! {field.span()=>
                if self.#member.is_none() {
                    self.#member = ::core::clone::Clone::clone(&from.#member);
                }
            },
            MergeRule::Append => quote_spanned! {field.span()=>
                self.#member.extend(from.#member.iter().cloned());
            },
            MergeRule::Nested => quote_spanned! {field.span()=>
                ::miruken::Options::merge(&mut self.#member, &from.#member);
            },
            MergeRule::Skip => quote! {},
            MergeRule::Default => quote_spanned! {field.span()=>
                if self.#member == <#ty as ::core::default::Default>::default() {
                    self.#member = ::core::clone::Clone::clone(&from.#member);
                }
            },
        });
    }
    let name = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    Ok(quote! {
        #[automatically_derived]
        impl #impl_generics ::miruken::Options for #name #ty_generics #where_clause {
            #[allow(unused_variables, clippy::clone_on_copy)]
            fn merge(&mut self, from: &Self) {
                #(#merges)*
            }
        }
    })
}
