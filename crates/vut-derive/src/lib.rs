//! Procedural derive macros for the VUT UI toolkit.
//!
//! Generates ergonomic constructors, builder methods, slot/children type transitions,
//! `#[vut(emit)]` / `#[vut(lens)]` setters, and `HasModifier` implementations for widgets.

use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{
    Data, DeriveInput, Fields, GenericArgument, GenericParam, Generics, Ident, PathArguments, Type,
    WhereClause, WherePredicate, parse_macro_input,
};

fn extract_option_inner(ty: &Type) -> Option<&Type> {
    if let Type::Path(p) = ty
        && p.qself.is_none()
        && let Some(segment) = p.path.segments.last()
        && segment.ident == "Option"
        && let PathArguments::AngleBracketed(inner_args) = &segment.arguments
        && let Some(GenericArgument::Type(inner_ty)) = inner_args.args.first()
    {
        return Some(inner_ty);
    }
    None
}

fn single_ident_type(ty: &Type) -> Option<&Ident> {
    if let Type::Path(p) = ty
        && p.qself.is_none()
        && p.path.leading_colon.is_none()
        && p.path.segments.len() == 1
        && let Some(seg) = p.path.segments.first()
        && matches!(seg.arguments, PathArguments::None)
    {
        return Some(&seg.ident);
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VutFieldAttr {
    Bind,
    Persist,
    Default,
    OnMount,
    OnUnmount,
    Children,
    Slot,
    Emit,
    Lens,
}

struct ParsedField {
    ident: Ident,
    ty: Type,
    attr: Option<VutFieldAttr>,
    slot_param: Option<Ident>,
}

struct ProcessedWidget {
    new_args: Vec<proc_macro2::TokenStream>,
    init_fields: Vec<proc_macro2::TokenStream>,
    builder_methods: Vec<proc_macro2::TokenStream>,
    slot_type_params: Vec<Ident>,
    has_modifier: bool,
}

fn parse_field_attr(field: &syn::Field) -> syn::Result<Option<VutFieldAttr>> {
    let mut vut_attr: Option<VutFieldAttr> = None;
    for attr in &field.attrs {
        if attr.path().is_ident("vut") {
            attr.parse_nested_meta(|meta| {
                vut_attr = Some(if meta.path.is_ident("bind") {
                    VutFieldAttr::Bind
                } else if meta.path.is_ident("persist") {
                    VutFieldAttr::Persist
                } else if meta.path.is_ident("default") {
                    VutFieldAttr::Default
                } else if meta.path.is_ident("on_mount") {
                    VutFieldAttr::OnMount
                } else if meta.path.is_ident("on_unmount") {
                    VutFieldAttr::OnUnmount
                } else if meta.path.is_ident("children") {
                    VutFieldAttr::Children
                } else if meta.path.is_ident("slot") {
                    VutFieldAttr::Slot
                } else if meta.path.is_ident("emit") {
                    VutFieldAttr::Emit
                } else if meta.path.is_ident("lens") {
                    VutFieldAttr::Lens
                } else {
                    return Err(meta.error(
                        "unsupported #[vut(...)] attribute; expected one of bind, persist, default, on_mount, on_unmount, children, slot, emit, lens",
                    ));
                });
                Ok(())
            })?;
        }
    }
    Ok(vut_attr)
}

fn generic_arg_tokens(
    generics: &Generics,
    replace: Option<(&Ident, proc_macro2::TokenStream)>,
    slot_unit_params: &[Ident],
) -> Vec<proc_macro2::TokenStream> {
    generics
        .params
        .iter()
        .map(|param| match param {
            GenericParam::Lifetime(lt) => {
                let l = &lt.lifetime;
                quote! { #l }
            }
            GenericParam::Const(cp) => {
                let id = &cp.ident;
                quote! { #id }
            }
            GenericParam::Type(tp) => {
                if let Some((target, ref replacement)) = replace
                    && tp.ident == *target
                {
                    return replacement.clone();
                }
                if slot_unit_params.contains(&tp.ident) {
                    return quote! { () };
                }
                let id = &tp.ident;
                quote! { #id }
            }
        })
        .collect()
}

fn filter_where_clause(
    where_clause: Option<&WhereClause>,
    removed_params: &[Ident],
) -> Option<proc_macro2::TokenStream> {
    let wc = where_clause?;
    let kept: Vec<&WherePredicate> = wc
        .predicates
        .iter()
        .filter(|pred| match pred {
            WherePredicate::Type(pt) => {
                single_ident_type(&pt.bounded_ty).is_none_or(|id| !removed_params.contains(id))
            }
            _ => true,
        })
        .collect();
    if kept.is_empty() {
        None
    } else {
        Some(quote! { where #(#kept),* })
    }
}

fn process_fields(
    name: &Ident,
    generics: &Generics,
    fields: syn::punctuated::Punctuated<syn::Field, syn::token::Comma>,
) -> syn::Result<ProcessedWidget> {
    let type_param_idents: Vec<Ident> = generics
        .params
        .iter()
        .filter_map(|p| match p {
            GenericParam::Type(tp) => Some(tp.ident.clone()),
            _ => None,
        })
        .collect();

    let mut parsed_fields = Vec::with_capacity(fields.len());
    let mut slot_type_params = Vec::new();
    let mut has_modifier = false;

    for field in fields {
        let Some(ident) = field.ident.clone() else {
            return Err(syn::Error::new_spanned(
                field.ty,
                "VutWidget only supports structs with named fields",
            ));
        };
        if ident == "modifier" {
            has_modifier = true;
        }
        let attr = parse_field_attr(&field)?;
        let slot_param = if matches!(attr, Some(VutFieldAttr::Children | VutFieldAttr::Slot)) {
            single_ident_type(&field.ty)
                .filter(|id| type_param_idents.contains(id))
                .cloned()
        } else {
            None
        };
        if let Some(ref sp) = slot_param
            && !slot_type_params.contains(sp)
        {
            slot_type_params.push(sp.clone());
        }
        parsed_fields.push(ParsedField {
            ident,
            ty: field.ty,
            attr,
            slot_param,
        });
    }

    let mut new_args = Vec::new();
    let mut init_fields = Vec::new();
    let mut builder_methods = Vec::new();

    for field in &parsed_fields {
        let f_name = &field.ident;
        let f_type = &field.ty;

        match field.attr {
            Some(VutFieldAttr::Default) => {
                init_fields.push(quote! { #f_name: core::default::Default::default() });
                builder_methods.push(quote! {
                    /// Sets this widget field value.
                    #[must_use]
                    pub fn #f_name(mut self, value: impl Into<#f_type>) -> Self {
                        self.#f_name = value.into();
                        self
                    }
                });
            }
            Some(VutFieldAttr::Persist) => {
                init_fields.push(quote! { #f_name: core::option::Option::None });
                builder_methods.push(quote! {
                    /// Sets the persistence state key for this widget.
                    #[must_use]
                    pub fn #f_name(mut self, value: impl Into<String>) -> Self {
                        self.#f_name = core::option::Option::Some(value.into());
                        self
                    }
                });
            }
            Some(VutFieldAttr::Bind | VutFieldAttr::OnMount | VutFieldAttr::OnUnmount) => {
                init_fields.push(quote! { #f_name: core::option::Option::None });
                let inner_ty = extract_option_inner(f_type).unwrap_or(f_type);
                builder_methods.push(quote! {
                    /// Attaches a binding or lifecycle target entity to this widget.
                    #[must_use]
                    pub fn #f_name(mut self, value: impl Into<#inner_ty>) -> Self {
                        self.#f_name = core::option::Option::Some(value.into());
                        self
                    }
                });
            }
            Some(VutFieldAttr::Emit | VutFieldAttr::Lens) => {
                if let Some(inner_ty) = extract_option_inner(f_type) {
                    init_fields.push(quote! { #f_name: core::option::Option::None });
                    builder_methods.push(quote! {
                        /// Configures this event emitter or ECS resource lens.
                        #[must_use]
                        pub fn #f_name(mut self, value: impl Into<#inner_ty>) -> Self {
                            self.#f_name = core::option::Option::Some(value.into());
                            self
                        }
                    });
                } else {
                    init_fields.push(quote! { #f_name: core::default::Default::default() });
                    builder_methods.push(quote! {
                        /// Configures this event emitter or ECS resource lens.
                        #[must_use]
                        pub fn #f_name(mut self, value: impl Into<#f_type>) -> Self {
                            self.#f_name = value.into();
                            self
                        }
                    });
                }
            }
            Some(VutFieldAttr::Children | VutFieldAttr::Slot) => {
                if let Some(ref sp) = field.slot_param {
                    init_fields.push(quote! { #f_name: () });
                    let next_param = format_ident!("__VutNextSlot");
                    let next_ty_args =
                        generic_arg_tokens(generics, Some((sp, quote! { #next_param })), &[]);
                    let other_moves: Vec<proc_macro2::TokenStream> = parsed_fields
                        .iter()
                        .filter(|other| other.ident != *f_name)
                        .map(|other| {
                            let id = &other.ident;
                            quote! { #id: self.#id }
                        })
                        .collect();
                    builder_methods.push(quote! {
                        /// Replaces this widget slot or children tuple.
                        #[must_use]
                        pub fn #f_name<#next_param: ::vut::widget::WidgetTuple>(
                            self,
                            #f_name: #next_param,
                        ) -> #name<#(#next_ty_args),*> {
                            #name {
                                #f_name,
                                #(#other_moves,)*
                            }
                        }
                    });
                } else if let Some(inner_ty) = extract_option_inner(f_type) {
                    init_fields.push(quote! { #f_name: core::option::Option::None });
                    builder_methods.push(quote! {
                        /// Sets this optional widget slot.
                        #[must_use]
                        pub fn #f_name(mut self, value: impl Into<#inner_ty>) -> Self {
                            self.#f_name = core::option::Option::Some(value.into());
                            self
                        }
                    });
                } else {
                    init_fields.push(quote! { #f_name: core::default::Default::default() });
                    builder_methods.push(quote! {
                        /// Sets this widget slot.
                        #[must_use]
                        pub fn #f_name(mut self, value: impl Into<#f_type>) -> Self {
                            self.#f_name = value.into();
                            self
                        }
                    });
                }
            }
            None if f_name == "modifier" => {
                init_fields.push(quote! { #f_name: ::vut::style::Modifier::new() });
            }
            None => {
                new_args.push(quote! { #f_name: impl Into<#f_type> });
                init_fields.push(quote! { #f_name: #f_name.into() });
            }
        }
    }

    Ok(ProcessedWidget {
        new_args,
        init_fields,
        builder_methods,
        slot_type_params,
        has_modifier,
    })
}

/// Derives `VutWidget` for a struct.
///
/// Supported field attributes:
/// - `#[vut(default)]`: initializes via `Default::default()` and generates a setter.
/// - `#[vut(persist)]`: initializes `Option<String>` to `None` and generates a state-key setter.
/// - `#[vut(bind)]` / `#[vut(on_mount)]` / `#[vut(on_unmount)]`: initializes `Option<T>` to `None` and generates a setter.
/// - `#[vut(children)]` / `#[vut(slot)]`: supports generic `WidgetTuple` slot transitions (defaulting to `()` in `new()`) or concrete optional slots.
/// - `#[vut(emit)]`: initializes an optional typed Bevy `Message` emitter payload and generates a setter.
/// - `#[vut(lens)]`: initializes an optional ECS resource lens field and generates a setter.
///
/// Produces a compile error if the input is not a struct with named fields.
#[proc_macro_derive(VutWidget, attributes(vut))]
pub fn vut_widget_derive(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let name = input.ident;
    let generics = input.generics;
    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();

    let processed = match input.data {
        Data::Struct(data_struct) => match data_struct.fields {
            Fields::Named(fields_named) => {
                match process_fields(&name, &generics, fields_named.named) {
                    Ok(res) => res,
                    Err(e) => return TokenStream::from(e.to_compile_error()),
                }
            }
            other => {
                return TokenStream::from(
                    syn::Error::new_spanned(other, "VutWidget requires named fields")
                        .to_compile_error(),
                );
            }
        },
        _ => {
            return TokenStream::from(
                syn::Error::new(
                    proc_macro2::Span::call_site(),
                    "VutWidget can only be derived for structs",
                )
                .to_compile_error(),
            );
        }
    };

    let ProcessedWidget {
        new_args,
        init_fields,
        builder_methods,
        slot_type_params,
        has_modifier,
    } = processed;

    let modifier_impl = if has_modifier {
        quote! {
            impl #impl_generics ::vut::style::HasModifier for #name #ty_generics #where_clause {
                fn modifier_mut(&mut self) -> &mut ::vut::style::Modifier {
                    &mut self.modifier
                }
            }
        }
    } else {
        quote! {}
    };

    let expanded = if slot_type_params.is_empty() {
        quote! {
            impl #impl_generics #name #ty_generics #where_clause {
                /// Creates a new widget instance.
                #[must_use]
                pub fn new(#(#new_args),*) -> Self {
                    Self {
                        #(#init_fields,)*
                    }
                }

                #(#builder_methods)*
            }

            #modifier_impl
        }
    } else {
        let new_impl_params: Vec<proc_macro2::TokenStream> = generics
            .params
            .iter()
            .filter_map(|p| match p {
                GenericParam::Type(tp) => {
                    if slot_type_params.contains(&tp.ident) {
                        None
                    } else {
                        let mut stripped = tp.clone();
                        stripped.default = None;
                        Some(quote! { #stripped })
                    }
                }
                GenericParam::Lifetime(lt) => Some(quote! { #lt }),
                GenericParam::Const(cp) => {
                    let mut stripped = cp.clone();
                    stripped.default = None;
                    Some(quote! { #stripped })
                }
            })
            .collect();
        let new_impl_generics = if new_impl_params.is_empty() {
            quote! {}
        } else {
            quote! { <#(#new_impl_params),*> }
        };
        let new_ty_args = generic_arg_tokens(&generics, None, &slot_type_params);
        let new_where = filter_where_clause(where_clause, &slot_type_params);

        quote! {
            impl #new_impl_generics #name<#(#new_ty_args),*> #new_where {
                /// Creates a new widget instance with empty `()` slot/children tuples.
                #[must_use]
                pub fn new(#(#new_args),*) -> Self {
                    Self {
                        #(#init_fields,)*
                    }
                }
            }

            impl #impl_generics #name #ty_generics #where_clause {
                #(#builder_methods)*
            }

            #modifier_impl
        }
    };

    TokenStream::from(expanded)
}
