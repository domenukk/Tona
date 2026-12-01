//! `#[node(transparent_wrapper = "...")]` delegation and zero-allocation `ProcessContext`
//! parameter-slice shifting for wrapper `GraphNode`s (such as `OversampleNode`).

use quote::{format_ident, quote};

use crate::{ast::ParameterInfo, codegen::ParamCodegen};

pub fn generate_transparent_wrapper_impl(
    krate: &proc_macro2::TokenStream,
    struct_name: &syn::Ident,
    field_ident: &syn::Ident,
    parameters: &[ParameterInfo],
    param_cg: &ParamCodegen,
    static_param_tokens: &[proc_macro2::TokenStream],
    can_auto_bypass: bool,
) -> proc_macro2::TokenStream {
    let static_param_count = parameters.len();
    let param_name_consts = &param_cg.name_consts;
    let param_idx_consts = &param_cg.idx_consts;
    let param_idx_match_arms = &param_cg.idx_match_arms;
    let set_fast_arms = &param_cg.set_fast_arms;
    let get_fast_arms = &param_cg.get_fast_arms;
    let param_enum_accessors = &param_cg.enum_accessors;
    let idx_to_name_arms: Vec<_> = parameters
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let idx = i as u32;
            let name = &p.name;
            quote! { #idx => ::core::option::Option::Some(#name), }
        })
        .collect();
    let wrapper_param_offset = static_param_count as u32;
    let fallback_trait_ident = format_ident!("TonaWrapperFallback{struct_name}");
    let wrapper_process_body = if static_param_count == 0 {
        quote! { self.process_buffer_impl(inputs, frames, pool, ctx) }
    } else {
        let snapshot_fields = &param_cg.snapshot_fields;
        let wrapper_slice_arms: Vec<_> = parameters
            .iter()
            .enumerate()
            .map(|(w_idx, pm)| {
                let w_idx_u32 = w_idx as u32;
                let min = pm.min;
                let max_tokens = if let (Some(ty), false) = (&pm.enum_type, pm.has_explicit_max) {
                    quote! { ((<#ty as #krate::graph::ParamEnum>::COUNT.saturating_sub(1)) as f32) }
                } else {
                    let m = pm.max;
                    quote! { #m }
                };
                quote! {
                    let __slice_opt = ctx.param_slice(#w_idx_u32).or_else(|| {
                        if ctx.parameter_registry.is_empty() {
                            ctx.get_parameter_slice_by_idx(#w_idx)
                        } else {
                            ::core::option::Option::None
                        }
                    });
                    if let ::core::option::Option::Some(__slice) = __slice_opt {
                        let __val = #krate::graph::Param::modulated(
                            __slice,
                            __saved_wrapper_params[#w_idx],
                            #min,
                            #max_tokens,
                        )
                        .at(0);
                        self.set_wrapper_parameter_fast(#w_idx_u32, __val);
                        __wrapper_modulated = true;
                    }
                }
            })
            .collect();
        quote! {
            if ctx.param_slices.iter().all(::core::option::Option::is_none) && ctx.parameters.is_empty() {
                return self.process_buffer_impl(inputs, frames, pool, ctx);
            }
            let __saved_wrapper_params: [f32; #static_param_count] = [#(#snapshot_fields),*];
            let mut __wrapper_modulated = false;
            #(#wrapper_slice_arms)*
            let mut __shifted_slices: [::core::option::Option<&[f32]>; #krate::graph::context::MAX_NODE_PARAMS] =
                [::core::option::Option::None; #krate::graph::context::MAX_NODE_PARAMS];
            if let ::core::option::Option::Some(__tail) = ctx.param_slices.get(#static_param_count..) {
                __shifted_slices[..__tail.len()].copy_from_slice(__tail);
            }
            let __legacy_registry_only =
                ctx.param_slices.iter().all(::core::option::Option::is_none)
                    && !ctx.parameter_registry.is_empty();
            let mut __shifted_params: [(usize, &[f32]); #krate::graph::context::MAX_NODE_PARAMS] =
                [(0, &[]); #krate::graph::context::MAX_NODE_PARAMS];
            let mut __shifted_len = 0usize;
            if !__legacy_registry_only {
                for &(idx, val_slice) in ctx.parameters {
                    if idx >= #static_param_count
                        && __shifted_len < #krate::graph::context::MAX_NODE_PARAMS
                    {
                        __shifted_params[__shifted_len] = (idx - #static_param_count, val_slice);
                        __shifted_len += 1;
                    }
                }
            }
            let mut __inner_ctx = *ctx;
            __inner_ctx.param_slices = &__shifted_slices;
            if !__legacy_registry_only {
                __inner_ctx.parameters = &__shifted_params[..__shifted_len];
            }
            let __out = self.process_buffer_impl(inputs, frames, pool, &__inner_ctx);
            if __wrapper_modulated {
                for (__w_idx, &__saved) in __saved_wrapper_params.iter().enumerate() {
                    self.set_wrapper_parameter_fast(__w_idx as u32, __saved);
                }
            }
            __out
        }
    };

    quote! {
        #[doc(hidden)]
        trait #fallback_trait_ident {
            fn activate_impl(&mut self, sr: f64, mf: usize);
            fn reset_impl(&mut self);
            fn latency_samples_impl(&self) -> u32;
        }
        impl #fallback_trait_ident for #struct_name {
            #[inline(always)]
            fn activate_impl(&mut self, sr: f64, mf: usize) {
                self.#field_ident.activate(sr, mf);
            }
            #[inline(always)]
            fn reset_impl(&mut self) {
                self.#field_ident.reset();
            }
            #[inline(always)]
            fn latency_samples_impl(&self) -> u32 {
                self.#field_ident.latency_samples()
            }
        }
        impl #struct_name {
            pub const WRAPPER_PARAM_COUNT: usize = #static_param_count;
            #(#param_name_consts)*
            #(#param_idx_consts)*
            #(#param_enum_accessors)*
            #[inline]
            pub const fn wrapper_parameter_name(idx: u32) -> ::core::option::Option<&'static str> {
                match idx {
                    #(#idx_to_name_arms)*
                    _ => ::core::option::Option::None,
                }
            }
            #[inline]
            pub fn wrapper_parameter_index(name: &str) -> ::core::option::Option<u32> {
                match name {
                    #(#param_idx_match_arms)*
                    _ => ::core::option::Option::None,
                }
            }
            #[inline(always)]
            pub fn set_wrapper_parameter_fast(&mut self, idx: u32, value: f32) -> bool {
                if !value.is_finite() {
                    return false;
                }
                match idx {
                    #(#set_fast_arms)*
                    _ => return false,
                }
                true
            }
            #[inline(always)]
            pub fn get_wrapper_parameter_fast(&self, idx: u32) -> ::core::option::Option<f32> {
                let val = match idx {
                    #(#get_fast_arms)*
                    _ => return ::core::option::Option::None,
                };
                ::core::option::Option::Some(val)
            }
        }
        impl #krate::graph::GraphNode for #struct_name {
            #krate::impl_graph_node_as_any!();
            #[inline(always)]
            fn definition(&self) -> #krate::graph::NodeDefinition {
                self.#field_ident.definition()
            }
            #[inline(always)]
            fn can_cluster(&self) -> bool {
                self.#field_ident.can_cluster()
            }
            #[inline(always)]
            fn leading_argument(&self) -> #krate::graph::LeadingArgument {
                self.#field_ident.leading_argument()
            }
            #[inline(always)]
            fn parameters(&self) -> #krate::alloc::vec::Vec<#krate::graph::ParameterDefinition> {
                let mut params = #krate::alloc::vec![#(#static_param_tokens),*];
                params.extend(self.#field_ident.parameters());
                params
            }
            #[inline(always)]
            fn set_parameter(&mut self, name: &str, value: #krate::graph::DataValue) {
                if value.as_control().is_some_and(|v| !v.is_finite()) {
                    return;
                }
                if let ::core::option::Option::Some(v) = value.as_control() {
                    if let ::core::option::Option::Some(w_idx) = Self::wrapper_parameter_index(name) {
                        self.set_wrapper_parameter_fast(w_idx, v);
                        use #krate::graph::node::NodeImplFallback;
                        self.set_parameter_impl(name, value);
                        return;
                    }
                }
                self.#field_ident.set_parameter(name, value);
            }
            #[inline(always)]
            fn get_parameter(&self, name: &str) -> ::core::option::Option<#krate::graph::DataValue> {
                if let ::core::option::Option::Some(w_idx) = Self::wrapper_parameter_index(name) {
                    if let ::core::option::Option::Some(val) = self.get_wrapper_parameter_fast(w_idx) {
                        return ::core::option::Option::Some(#krate::graph::DataValue::Control(val));
                    }
                }
                self.#field_ident.get_parameter(name)
            }
            #[inline(always)]
            fn set_parameter_fast(&mut self, idx: u32, value: f32) {
                if !value.is_finite() {
                    return;
                }
                if idx < #wrapper_param_offset {
                    self.set_wrapper_parameter_fast(idx, value);
                    if let ::core::option::Option::Some(__name) = Self::wrapper_parameter_name(idx) {
                        use #krate::graph::node::NodeImplFallback;
                        self.set_parameter_impl(__name, #krate::graph::DataValue::Control(value));
                    }
                } else {
                    self.#field_ident.set_parameter_fast(idx - #wrapper_param_offset, value);
                }
            }
            #[inline(always)]
            fn get_parameter_fast(&self, idx: u32) -> ::core::option::Option<f32> {
                if idx < #wrapper_param_offset {
                    self.get_wrapper_parameter_fast(idx)
                } else {
                    self.#field_ident.get_parameter_fast(idx - #wrapper_param_offset)
                }
            }
            #[inline(always)]
            fn set_string_parameter(&mut self, name: &str, value: &str) {
                self.#field_ident.set_string_parameter(name, value);
            }
            #[inline(always)]
            fn get_string_parameter(&self, name: &str) -> ::core::option::Option<#krate::alloc::string::String> {
                self.#field_ident.get_string_parameter(name)
            }
            #[inline(always)]
            fn handle_message(&mut self, message: #krate::graph::GraphMessage) {
                self.#field_ident.handle_message(message)
            }
            #[inline(always)]
            fn handle_midi_event(&mut self, event: #krate::events::TimedMidiEvent) {
                self.#field_ident.handle_midi_event(event)
            }
            #[inline(always)]
            fn get_display_info(&self) -> ::core::option::Option<#krate::alloc::string::String> {
                self.#field_ident.get_display_info()
            }
            #[inline(always)]
            fn active_voices(&self) -> u32 {
                self.#field_ident.active_voices()
            }
            #[inline(always)]
            fn is_generator(&self) -> bool {
                self.#field_ident.is_generator()
            }
            #[inline(always)]
            fn poll_status(&mut self) -> ::core::option::Option<#krate::status::StatusUpdate> {
                self.#field_ident.poll_status()
            }
            #[inline(always)]
            fn get_midi_output(&mut self) -> ::core::option::Option<#krate::alloc::vec::Vec<#krate::events::TimedMidiEvent>> {
                self.#field_ident.get_midi_output()
            }
            #[inline(always)]
            fn activate(&mut self, _sr: f64, _mf: usize) {
                use #fallback_trait_ident as _;
                self.activate_impl(_sr, _mf);
            }
            #[inline(always)]
            fn deactivate(&mut self) {
                self.#field_ident.deactivate();
            }
            #[inline(always)]
            fn flush(&mut self) {
                self.#field_ident.flush();
            }
            #[inline(always)]
            fn reset(&mut self) {
                use #fallback_trait_ident as _;
                self.reset_impl();
            }
            #[inline(always)]
            fn tick(&mut self) -> bool {
                self.#field_ident.tick()
            }
            #[inline(always)]
            fn tail_samples(&self) -> u32 {
                self.#field_ident.tail_samples()
            }
            #[inline(always)]
            fn latency_samples(&self) -> u32 {
                use #fallback_trait_ident as _;
                self.latency_samples_impl()
            }
            #[inline(always)]
            fn is_heavy(&self) -> bool {
                use #krate::graph::node::NodeImplFallback;
                self.is_heavy_impl() || self.#field_ident.is_heavy()
            }
            #[inline(always)]
            fn process_buffer(
                &mut self,
                inputs: #krate::graph::DataBatch,
                frames: usize,
                pool: &mut #krate::graph::AudioBufferPool,
                ctx: &#krate::graph::ProcessContext<'_>,
            ) -> #krate::graph::DataBatch {
                let _denormal_guard = #krate::dsp::denormal::ScopedFlushDenormal::new();
                #wrapper_process_body
            }
            #[inline(always)]
            fn can_auto_bypass(&self) -> bool {
                #can_auto_bypass || self.#field_ident.can_auto_bypass()
            }
            #[inline(always)]
            fn is_bypassed(&self) -> bool {
                self.#field_ident.is_bypassed()
            }
            #[inline(always)]
            fn set_bypass(&mut self, bypass: bool) {
                self.#field_ident.set_bypass(bypass);
            }
            #[inline(always)]
            fn subsystem_role(&self) -> #krate::graph::NodeSubsystemRole {
                self.#field_ident.subsystem_role()
            }
        }
    }
}
