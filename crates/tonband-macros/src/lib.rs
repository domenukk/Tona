#![doc = include_str!("../README.md")]

extern crate proc_macro;
use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{Fields, LitFloat, LitStr, parse_macro_input};

mod ast;
mod codegen;
mod generate;
mod io_structs;
mod param_enum;
mod parse;
mod wrapper;

use ast::{GroupInfo, ParameterGridInfo, ParameterInfo, VisualizerInfo, expr_to_usize};
use codegen::{
    generate_feedback_tokens, generate_grid_codegen, generate_group_codegen,
    generate_input_accessors, generate_param_codegen, generate_port_consts,
    generate_port_def_tokens, generate_state_struct, generate_static_param_tokens,
};
use generate::resolve_tonband_crate;
use io_structs::generate_node_io_structs;
use parse::{
    parse_crate_path, parse_enum_labels_value, parse_enum_type, parse_group, parse_group_ports,
    parse_parameter_grid, parse_ports, parse_visualizer,
};
use wrapper::generate_transparent_wrapper_impl;

/// Derives `tonband::graph::ParamEnum` for a discrete parameter enum.
#[proc_macro_derive(ParamEnum, attributes(param_enum))]
pub fn derive_param_enum(input: TokenStream) -> TokenStream {
    param_enum::derive_param_enum_impl(input)
}

/// The `#[audio_node]` attribute macro.
///
/// Generates port structs, trait implementations, and serialization support
/// for an audio graph node from its `#[node(...)]`, `#[inputs(...)]`, and
/// `#[outputs(...)]` annotations. Malformed inputs emit spanned `compile_error!`
/// diagnostics without panicking.
#[proc_macro_attribute]
pub fn audio_node(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let mut input = parse_macro_input!(item as syn::ItemStruct);
    let original_attrs = input.attrs.clone();
    input.attrs.retain(|a| {
        !a.path().is_ident("node")
            && !a.path().is_ident("inputs")
            && !a.path().is_ident("input")
            && !a.path().is_ident("outputs")
            && !a.path().is_ident("output")
            && !a.path().is_ident("group")
            && !a.path().is_ident("group_ports")
            && !a.path().is_ident("visualizer")
            && !a.path().is_ident("parameter_grid")
    });

    let struct_name = input.ident.clone();

    let mut node_name = struct_name.to_string();
    let mut node_doc = String::new();
    let mut crate_override: Option<syn::Path> = None;
    let mut manual_state = false;
    let mut transparent_wrapper: Option<String> = None;
    let mut is_source = false;
    let mut dynamic_ports: Option<syn::Expr> = None;
    let mut manual_process = false;
    let mut input_ports = Vec::new();
    let mut output_ports = Vec::new();
    let mut group: Option<GroupInfo> = None;
    let mut group_ports_parsed = Vec::new();
    let mut can_auto_bypass = false;
    let mut cannot_cluster = false;
    let mut leading_argument: Option<syn::Ident> = None;
    let mut parse_errors: Vec<syn::Error> = Vec::new();
    let mut visualizer_info: Option<VisualizerInfo> = None;
    let mut parameter_grid: Option<ParameterGridInfo> = None;

    for attr in &original_attrs {
        if attr.path().is_ident("node") {
            if let Err(e) = attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("name") {
                    let lit: LitStr = meta.value()?.parse()?;
                    node_name = lit.value();
                } else if meta.path.is_ident("doc") {
                    let lit: LitStr = meta.value()?.parse()?;
                    node_doc = lit.value();
                } else if meta.path.is_ident("crate") {
                    crate_override = Some(parse_crate_path(meta.value()?)?);
                } else if meta.path.is_ident("manual_state") {
                    manual_state = true;
                } else if meta.path.is_ident("transparent_wrapper") {
                    let lit: LitStr = meta.value()?.parse()?;
                    transparent_wrapper = Some(lit.value());
                } else if meta.path.is_ident("source") {
                    is_source = true;
                } else if meta.path.is_ident("manual_process") {
                    manual_process = true;
                } else if meta.path.is_ident("dynamic_ports") {
                    let lit: LitStr = meta.value()?.parse()?;
                    let expr = syn::parse_str::<syn::Expr>(&lit.value()).map_err(|err| {
                        syn::Error::new(
                            lit.span(),
                            format!("invalid `dynamic_ports` expression: {err}"),
                        )
                    })?;
                    dynamic_ports = Some(expr);
                } else if meta.path.is_ident("cannot_cluster") {
                    cannot_cluster = true;
                } else if meta.path.is_ident("bypassable") {
                    can_auto_bypass = true;
                } else if meta.path.is_ident("effect")
                    || meta.path.is_ident("filter")
                    || meta.path.is_ident("utility")
                    || meta.path.is_ident("analyzer")
                    || meta.path.is_ident("synth")
                    || meta.path.is_ident("generate_state")
                    || meta.path.is_ident("has_messages")
                    || meta.path.is_ident("manual_default")
                {
                    // Validated declarative node classification/capability flags.
                } else if meta.path.is_ident("leading") {
                    let lit: LitStr = meta.value()?.parse()?;
                    let variant = match lit.value().as_str() {
                        "variant" => "Variant",
                        "source" => "Source",
                        "members" => "Members",
                        other => {
                            return Err(syn::Error::new(
                                lit.span(),
                                format!(
                                    "unknown `leading = \"{other}\"`; expected variant, source or members"
                                ),
                            ));
                        }
                    };
                    leading_argument = Some(format_ident!("{variant}"));
                } else {
                    return Err(meta.error("unknown #[node(...)] attribute"));
                }
                Ok(())
            }) {
                parse_errors.push(e);
            }
        } else if attr.path().is_ident("inputs") || attr.path().is_ident("input") {
            match parse_ports(attr) {
                Ok(ports) => input_ports.extend(ports),
                Err(e) => parse_errors.push(e),
            }
        } else if attr.path().is_ident("outputs") || attr.path().is_ident("output") {
            match parse_ports(attr) {
                Ok(ports) => output_ports.extend(ports),
                Err(e) => parse_errors.push(e),
            }
        } else if attr.path().is_ident("group") {
            match parse_group(attr) {
                Ok(g) => group = Some(g),
                Err(e) => parse_errors.push(e),
            }
        } else if attr.path().is_ident("group_ports") {
            match parse_group_ports(attr) {
                Ok(ports) => group_ports_parsed = ports,
                Err(e) => parse_errors.push(e),
            }
        } else if attr.path().is_ident("visualizer") {
            match parse_visualizer(attr) {
                Ok(v) => visualizer_info = Some(v),
                Err(e) => parse_errors.push(e),
            }
        } else if attr.path().is_ident("parameter_grid") {
            match parse_parameter_grid(attr) {
                Ok(g) => parameter_grid = Some(g),
                Err(e) => parse_errors.push(e),
            }
        }
    }

    if !parse_errors.is_empty() {
        let mut combined = parse_errors.remove(0);
        for e in parse_errors {
            combined.combine(e);
        }
        return TokenStream::from(combined.to_compile_error());
    }

    if !group_ports_parsed.is_empty() && group.is_none() {
        return TokenStream::from(
            syn::Error::new(
                struct_name.span(),
                format!(
                    "Node `{node_name}` declares #[group_ports(...)] without a companion #[group(name = \"...\", count = \"...\")] attribute."
                ),
            )
            .to_compile_error(),
        );
    }

    if node_doc.is_empty() {
        return TokenStream::from(
            syn::Error::new(
                struct_name.span(),
                format!(
                    "Node `{node_name}` is missing required `doc = \"path/to/docs.md\"` in #[node(...)]. \
                     All nodes must reference their documentation."
                ),
            )
            .to_compile_error(),
        );
    }

    let krate_info = resolve_tonband_crate(crate_override.as_ref());
    let krate = &krate_info.tokens;

    let mut parameters: Vec<ParameterInfo> = input_ports
        .iter()
        .filter_map(|p| {
            let param = p.param.as_ref()?;
            Some(ParameterInfo {
                name: p.name.clone(),
                label: param.label.clone(),
                min: param.min,
                max: param.max,
                has_explicit_max: param.has_explicit_max,
                default: param.default,
                unit: param.unit.clone(),
                doc: p.doc.clone(),
                display_feedback: param.display_feedback,
                integer: param.integer,
                enum_labels: param.enum_labels.clone(),
                enum_type: param.enum_type.clone(),
            })
        })
        .collect();

    if let Fields::Named(named) = &input.fields {
        for field in &named.named {
            let Some(field_ident) = field.ident.as_ref() else {
                continue;
            };
            let field_name = field_ident.to_string();
            for attr in &field.attrs {
                if !attr.path().is_ident("parameter") {
                    continue;
                }
                if parameters.iter().any(|p| p.name == field_name) {
                    continue;
                }
                match parse_field_parameter(attr, &field_name) {
                    Ok(param) => parameters.push(param),
                    Err(err) => return TokenStream::from(err.to_compile_error()),
                }
            }
        }
    }

    if let Err(err) = append_missing_parameter_fields(&mut input, &struct_name, &parameters) {
        return TokenStream::from(err.to_compile_error());
    }
    if visualizer_info.is_some()
        && let Err(err) = append_visualizer_field(&mut input, krate, &struct_name)
    {
        return TokenStream::from(err.to_compile_error());
    }

    if let Fields::Named(ref mut fields) = input.fields {
        for field in &mut fields.named {
            field.attrs.retain(|a| !a.path().is_ident("parameter"));
        }
    }

    let static_input_count: usize = input_ports
        .iter()
        .filter(|p| p.port)
        .map(|p| p.count.as_ref().and_then(expr_to_usize).unwrap_or(1))
        .sum();
    let static_output_count: usize = output_ports
        .iter()
        .map(|p| p.count.as_ref().and_then(expr_to_usize).unwrap_or(1))
        .sum();
    let static_param_count = parameters.len();
    let grid_param_count = parameter_grid.as_ref().map_or(0, |g| g.rows * g.cols);
    let total_param_count = static_param_count + grid_param_count;

    let (input_consts, output_consts) = generate_port_consts(&input_ports, &output_ports);
    let param_cg = generate_param_codegen(krate, &parameters);
    let grid_cg = generate_grid_codegen(krate, parameter_grid.as_ref(), static_param_count);
    let input_accessors = generate_input_accessors(krate, &input_ports);
    let def_input_tokens = generate_port_def_tokens(krate, &input_ports, "input");
    let def_output_tokens = generate_port_def_tokens(krate, &output_ports, "output");
    let static_param_tokens = generate_static_param_tokens(krate, &parameters);
    let grp = group.as_ref();
    let group_cg = generate_group_codegen(krate, grp, &group_ports_parsed);

    let io_cg = generate_node_io_structs(
        krate,
        &struct_name,
        &input_ports,
        &output_ports,
        grp,
        &group_ports_parsed,
    );

    let create_input_batch_logic = if let Some(grp) = grp {
        let count_expr = &grp.count_expr;
        let n_group_ports = group_ports_parsed.iter().filter(|gp| gp.port).count();
        quote! {
            let total = Self::STATIC_INPUT_COUNT + ((#count_expr) * #n_group_ports);
            #krate::graph::DataBatch::with_capacity_and_pool(total, pool)
        }
    } else {
        quote! { #krate::graph::DataBatch::with_capacity_and_pool(Self::INPUT_COUNT, pool) }
    };

    let (state_struct_def, node_state_impl) = generate_state_struct(
        &krate_info,
        &struct_name,
        &node_name,
        &parameters,
        manual_state,
    );

    let feedback_tokens = generate_feedback_tokens(krate, &parameters);
    let pass_through_logic =
        build_pass_through_tokens(&input_ports, &output_ports, can_auto_bypass);
    let (visualizer_activate_tokens, visualizer_tokens) = if let Some(v_info) = &visualizer_info {
        let decimation = v_info.decimation;
        (
            quote! {
                self.__visualizer_output.configure(0, #decimation);
                self.__visualizer_output.preallocate(_mf.saturating_mul(2));
            },
            quote! {
                if let ::core::option::Option::Some(ipc_queue) = ctx.ipc_status_queue {
                    if let ::core::option::Option::Some(#krate::graph::DataValue::Audio(buf)) = output_batch.get(0) {
                        self.__visualizer_output.configure(ctx.node_id.0.as_u128() as u32, #decimation);
                        self.__visualizer_output.push_samples(buf.as_raw(), pool, ::core::option::Option::Some(ipc_queue));
                    }
                }
            },
        )
    } else {
        (quote! {}, quote! {})
    };

    let node_inputs_struct_name = &io_cg.node_inputs_struct_name;
    let node_outputs_writer_name = &io_cg.node_outputs_writer_name;
    let input_take_stmts = &io_cg.input_take_stmts;
    let construct_input_fields = &io_cg.construct_input_fields;
    let group_input_init = &io_cg.group_input_init;
    let writer_init = &io_cg.writer_init;
    let slice_split_stmt = if grp.is_some() {
        quote! {
            let __inputs_slice = inputs.as_mut_slice();
            let __static_split = Self::STATIC_INPUT_COUNT.min(__inputs_slice.len());
            let (_static_inputs, _group_inputs) = __inputs_slice.split_at_mut(__static_split);
        }
    } else {
        quote! {
            let _static_inputs = inputs.as_slice();
        }
    };

    let process_buffer_impl = if manual_process {
        quote! {
            #[inline(always)]
            fn process_buffer(
                &mut self,
                mut inputs: #krate::graph::DataBatch,
                frames: usize,
                pool: &mut #krate::graph::AudioBufferPool,
                ctx: &#krate::graph::ProcessContext<'_>,
            ) -> #krate::graph::DataBatch {
                let _denormal_guard = #krate::dsp::denormal::ScopedFlushDenormal::new();
                #pass_through_logic
                self.process_buffer_impl(inputs, frames, pool, ctx)
            }
        }
    } else {
        let (save_params_stmt, restore_params_stmt) = if static_param_count > 0 {
            (
                quote! { let __saved_params = self.param_snapshot(); },
                quote! {
                    for (idx, slot) in ctx.param_slices.iter().enumerate().take(#static_param_count) {
                        if slot.is_some() {
                            self.set_parameter_fast(idx as u32, __saved_params[idx]);
                        }
                    }
                    for &(idx, _) in ctx.parameters {
                        if let ::core::option::Option::Some(&saved) = __saved_params.get(idx) {
                            self.set_parameter_fast(idx as u32, saved);
                        }
                    }
                },
            )
        } else {
            (quote! {}, quote! {})
        };
        quote! {
            #[inline(always)]
            fn process_buffer(
                &mut self,
                mut inputs: #krate::graph::DataBatch,
                frames: usize,
                pool: &mut #krate::graph::AudioBufferPool,
                ctx: &#krate::graph::ProcessContext<'_>,
            ) -> #krate::graph::DataBatch {
                let _denormal_guard = #krate::dsp::denormal::ScopedFlushDenormal::new();
                #pass_through_logic
                #save_params_stmt
                #(#input_take_stmts)*
                {
                    #slice_split_stmt
                    let node_inputs = #node_inputs_struct_name {
                        #(#construct_input_fields)*
                        #group_input_init
                        _marker: ::core::marker::PhantomData,
                    };
                    let mut output_batch = self.create_output_batch(pool);
                    let mut node_outputs = #node_outputs_writer_name {
                        batch: &mut output_batch,
                        #(#writer_init),*
                    };
                    self.process(node_inputs, &mut node_outputs, frames, pool, ctx);
                    #(#feedback_tokens)*
                    #restore_params_stmt
                    #visualizer_tokens
                    inputs.return_to_pool(pool);
                    output_batch
                }
            }
        }
    };

    let dynamic_ports_logic = if let Some(func_expr) = &dynamic_ports {
        quote! { #func_expr(&mut def); }
    } else {
        quote! {}
    };

    let can_cluster_val = !cannot_cluster;
    let leading_argument_fn = leading_argument.map(|variant| {
        quote! {
            fn leading_argument(&self) -> #krate::graph::LeadingArgument {
                #krate::graph::LeadingArgument::#variant
            }
        }
    });

    let expanded = if let Some(wrapper_field) = transparent_wrapper {
        let field_ident = format_ident!("{wrapper_field}");
        generate_transparent_wrapper_impl(
            krate,
            &struct_name,
            &field_ident,
            &parameters,
            &param_cg,
            &static_param_tokens,
            can_auto_bypass,
        )
    } else {
        let node_inputs_def = &io_cg.node_inputs_def;
        let node_outputs_writer_def = &io_cg.node_outputs_writer_def;
        let group_iterator_def = &io_cg.group_iterator_def;
        let param_name_consts = &param_cg.name_consts;
        let param_idx_consts = &param_cg.idx_consts;
        let param_idx_match_arms = &param_cg.idx_match_arms;
        let set_fast_arms = &param_cg.set_fast_arms;
        let get_fast_arms = &param_cg.get_fast_arms;
        let snapshot_fields = &param_cg.snapshot_fields;
        let param_enum_accessors = &param_cg.enum_accessors;
        let grid_param_defs_logic = &grid_cg.param_defs_logic;
        let grid_set_logic = &grid_cg.set_logic;
        let grid_get_logic = &grid_cg.get_logic;
        let grid_set_fast_logic = &grid_cg.set_fast_logic;
        let grid_get_fast_logic = &grid_cg.get_fast_logic;
        let grid_param_index_logic = &grid_cg.param_index_logic;
        let group_def_logic = &group_cg.def_logic;
        let group_param_logic = &group_cg.param_logic;
        let group_set_logic = &group_cg.set_logic;
        let group_get_logic = &group_cg.get_logic;

        quote! {
            #node_inputs_def
            #node_outputs_writer_def
            #group_iterator_def
            #state_struct_def
            #node_state_impl
            impl #struct_name {
                pub const NODE_NAME: &'static str = #node_name;
                pub const NODE_DOC: &'static str = #node_doc;
                pub const INPUT_COUNT: usize = #static_input_count;
                pub const STATIC_INPUT_COUNT: usize = #static_input_count;
                pub const OUTPUT_COUNT: usize = #static_output_count;
                pub const PARAM_COUNT: usize = #total_param_count;
                #(#input_consts)*
                #(#output_consts)*
                #(#param_name_consts)*
                #(#param_idx_consts)*
                #(#param_enum_accessors)*
                #(#input_accessors)*
                #[inline(always)]
                pub fn create_input_batch(&self, pool: &mut #krate::graph::AudioBufferPool) -> #krate::graph::DataBatch {
                    #create_input_batch_logic
                }
                #[inline(always)]
                pub fn create_output_batch(&self, pool: &mut #krate::graph::AudioBufferPool) -> #krate::graph::DataBatch {
                    #krate::graph::DataBatch::with_capacity_and_pool(Self::OUTPUT_COUNT, pool)
                }
                #[inline]
                pub fn parameter_index(name: &str) -> ::core::option::Option<u32> {
                    match name {
                        #(#param_idx_match_arms)*
                        _ => { #grid_param_index_logic ::core::option::Option::None }
                    }
                }
                #[inline(always)]
                pub fn set_parameter_fast(&mut self, idx: u32, value: f32) {
                    if !value.is_finite() {
                        return;
                    }
                    match idx {
                        #(#set_fast_arms)*
                        _ => { #grid_set_fast_logic }
                    }
                }
                #[inline(always)]
                pub fn get_parameter_fast(&self, idx: u32) -> f32 {
                    match idx {
                        #(#get_fast_arms)*
                        _ => { #grid_get_fast_logic 0.0 }
                    }
                }
                #[inline(always)]
                pub fn param_snapshot(&self) -> [f32; #static_param_count] {
                    [#(#snapshot_fields),*]
                }
                #[inline(always)]
                pub fn params_changed(&self, prev: &[f32; #static_param_count]) -> bool {
                    &self.param_snapshot() != prev
                }
                #[inline(always)]
                pub fn param_changed(&self, prev: &[f32; #static_param_count], idx: u32) -> bool {
                    let idx_usize = idx as usize;
                    if idx_usize < #static_param_count {
                        self.get_parameter_fast(idx) != prev[idx_usize]
                    } else {
                        false
                    }
                }
            }
            impl #krate::graph::GraphNode for #struct_name {
                #krate::impl_graph_node_as_any!();
                fn definition(&self) -> #krate::graph::NodeDefinition {
                    let mut def = #krate::graph::NodeDefinition {
                        name: #node_name.into(),
                        inputs: #krate::alloc::vec::Vec::new(),
                        outputs: #krate::alloc::vec::Vec::new(),
                    };
                    #(#def_input_tokens)*
                    #(#def_output_tokens)*
                    #group_def_logic;
                    #dynamic_ports_logic
                    def
                }
                fn can_cluster(&self) -> bool {
                    #can_cluster_val
                }
                #leading_argument_fn
                fn parameters(&self) -> #krate::alloc::vec::Vec<#krate::graph::ParameterDefinition> {
                    let mut params = #krate::alloc::vec![#(#static_param_tokens),*];
                    #group_param_logic
                    #grid_param_defs_logic
                    {
                        use #krate::graph::node::NodeImplFallback;
                        params.extend(self.extra_parameters_impl());
                    }
                    params
                }
                fn set_parameter(&mut self, name: &str, value: #krate::graph::DataValue) {
                    if value.as_control().is_some_and(|v| !v.is_finite()) {
                        return;
                    }
                    let mut value = value;
                    if let ::core::option::Option::Some(v) = value.as_control() {
                        if let ::core::option::Option::Some(idx) = Self::parameter_index(name) {
                            self.set_parameter_fast(idx, v);
                            value = #krate::graph::DataValue::Control(self.get_parameter_fast(idx));
                        } else {
                            #group_set_logic
                            #grid_set_logic
                        }
                    }
                    use #krate::graph::node::NodeImplFallback;
                    self.set_parameter_impl(name, value);
                }
                fn get_parameter(&self, name: &str) -> ::core::option::Option<#krate::graph::DataValue> {
                    if let ::core::option::Option::Some(idx) = Self::parameter_index(name) {
                        return ::core::option::Option::Some(#krate::graph::DataValue::Control(self.get_parameter_fast(idx)));
                    }
                    #group_get_logic
                    #grid_get_logic
                    use #krate::graph::node::NodeImplFallback;
                    self.get_parameter_impl(name)
                }
                fn set_string_parameter(&mut self, name: &str, value: &str) {
                    use #krate::graph::node::NodeImplFallback;
                    self.set_string_parameter_impl(name, value);
                }
                fn get_string_parameter(&self, name: &str) -> ::core::option::Option<#krate::alloc::string::String> {
                    use #krate::graph::node::NodeImplFallback;
                    self.get_string_parameter_impl(name)
                }
                #[inline(always)]
                fn set_parameter_fast(&mut self, idx: u32, value: f32) {
                    self.set_parameter_fast(idx, value);
                }
                #[inline(always)]
                fn get_parameter_fast(&self, idx: u32) -> ::core::option::Option<f32> {
                    ::core::option::Option::Some(self.get_parameter_fast(idx))
                }
                #process_buffer_impl
                fn handle_message(&mut self, _message: #krate::graph::GraphMessage) {
                    use #krate::graph::node::NodeImplFallback;
                    self.handle_message_impl(_message);
                }
                fn handle_midi_event(&mut self, _event: #krate::events::TimedMidiEvent) {
                    use #krate::graph::node::NodeImplFallback;
                    self.handle_midi_event_impl(_event);
                }
                fn active_voices(&self) -> u32 {
                    use #krate::graph::node::NodeImplFallback;
                    self.active_voices_impl()
                }
                fn poll_status(&mut self) -> ::core::option::Option<#krate::status::StatusUpdate> {
                    use #krate::graph::node::NodeImplFallback;
                    self.poll_status_impl()
                }
                fn get_midi_output(&mut self) -> ::core::option::Option<#krate::alloc::vec::Vec<#krate::events::TimedMidiEvent>> {
                    use #krate::graph::node::NodeImplFallback;
                    self.get_midi_output_impl()
                }
                fn latency_samples(&self) -> u32 {
                    use #krate::graph::node::NodeImplFallback;
                    self.latency_samples_impl()
                }
                fn reset(&mut self) {
                    use #krate::graph::node::NodeImplFallback;
                    self.reset_impl();
                }
                fn tail_samples(&self) -> u32 {
                    if #is_source {
                        u32::MAX
                    } else {
                        use #krate::graph::node::NodeImplFallback;
                        self.tail_samples_impl()
                    }
                }
                fn activate(&mut self, _sr: f64, _mf: usize) {
                    #visualizer_activate_tokens
                    use #krate::graph::node::NodeImplFallback;
                    self.activate_impl(_sr, _mf);
                }
                fn deactivate(&mut self) {
                    use #krate::graph::node::NodeImplFallback;
                    self.deactivate_impl();
                }
                fn flush(&mut self) {
                    use #krate::graph::node::NodeImplFallback;
                    self.flush_impl();
                }
                fn is_generator(&self) -> bool {
                    #is_source
                }
                fn can_auto_bypass(&self) -> bool {
                    #can_auto_bypass
                }
                fn is_bypassed(&self) -> bool {
                    use #krate::graph::node::NodeImplFallback;
                    self.is_bypassed_impl()
                }
                fn set_bypass(&mut self, _bypass: bool) {
                    use #krate::graph::node::NodeImplFallback;
                    self.set_bypass_impl(_bypass);
                }
                fn subsystem_role(&self) -> #krate::graph::NodeSubsystemRole {
                    use #krate::graph::node::NodeImplFallback;
                    self.subsystem_role_impl()
                }
            }
        }
    };

    TokenStream::from(quote! { #input #expanded })
}

fn parse_field_parameter(attr: &syn::Attribute, field_name: &str) -> syn::Result<ParameterInfo> {
    let mut label = field_name.to_string();
    let mut min = 0.0f32;
    let mut max = 1.0f32;
    let mut has_explicit_max = false;
    let mut default = 0.0f32;
    let mut unit = String::new();
    let mut doc = String::new();
    let mut display_feedback = false;
    let mut integer = false;
    let mut enum_labels: Vec<String> = Vec::new();
    let mut enum_type: Option<syn::Type> = None;

    attr.parse_nested_meta(|meta| {
        if meta.path.is_ident("label") {
            let lit: LitStr = meta.value()?.parse()?;
            label = lit.value();
        } else if meta.path.is_ident("display_feedback") {
            display_feedback = true;
        } else if meta.path.is_ident("integer")
            || meta.path.is_ident("boolean")
            || meta.path.is_ident("bool")
            || meta.path.is_ident("is_bool")
        {
            integer = true;
        } else if meta.path.is_ident("labels") || meta.path.is_ident("enum_labels") {
            parse_enum_labels_value(meta.value()?, &mut enum_labels)?;
            integer = true;
        } else if meta.path.is_ident("enum_type") {
            enum_type = Some(parse_enum_type(meta.value()?)?);
            integer = true;
        } else if meta.path.is_ident("min") {
            let lit: LitFloat = meta.value()?.parse()?;
            min = lit.base10_parse::<f32>()?;
        } else if meta.path.is_ident("max") {
            let lit: LitFloat = meta.value()?.parse()?;
            max = lit.base10_parse::<f32>()?;
            has_explicit_max = true;
        } else if meta.path.is_ident("default") {
            let lit: LitFloat = meta.value()?.parse()?;
            default = lit.base10_parse::<f32>()?;
        } else if meta.path.is_ident("unit") {
            let lit: LitStr = meta.value()?.parse()?;
            unit = lit.value();
        } else if meta.path.is_ident("doc") {
            let lit: LitStr = meta.value()?.parse()?;
            doc = lit.value();
        } else {
            return Err(meta.error("unknown #[parameter] attribute"));
        }
        Ok(())
    })?;

    if !has_explicit_max && !enum_labels.is_empty() {
        max = (enum_labels.len().saturating_sub(1)) as f32;
    }

    Ok(ParameterInfo {
        name: field_name.to_string(),
        label,
        min,
        max,
        has_explicit_max,
        default,
        unit,
        doc,
        display_feedback,
        integer,
        enum_labels,
        enum_type,
    })
}

fn append_missing_parameter_fields(
    input: &mut syn::ItemStruct,
    struct_name: &syn::Ident,
    parameters: &[ParameterInfo],
) -> syn::Result<()> {
    let struct_fields: Vec<String> = match &input.fields {
        Fields::Named(named) => named
            .named
            .iter()
            .filter_map(|f| f.ident.as_ref().map(std::string::ToString::to_string))
            .collect(),
        _ => Vec::new(),
    };

    let fields_to_add: Vec<&ParameterInfo> = parameters
        .iter()
        .filter(|param| !struct_fields.contains(&param.name))
        .collect();
    if fields_to_add.is_empty() {
        return Ok(());
    }

    match &mut input.fields {
        Fields::Named(named) => {
            for param in fields_to_add {
                let field_name = generate::safe_field_ident(&param.name);
                let new_field: syn::Field = syn::parse_quote! { pub #field_name: f32 };
                named.named.push(new_field);
            }
        }
        Fields::Unit => {
            let mut named_fields = syn::FieldsNamed {
                brace_token: syn::token::Brace::default(),
                named: syn::punctuated::Punctuated::new(),
            };
            for param in fields_to_add {
                let field_name = generate::safe_field_ident(&param.name);
                let new_field: syn::Field = syn::parse_quote! { pub #field_name: f32 };
                named_fields.named.push(new_field);
            }
            input.fields = Fields::Named(named_fields);
            input.semi_token = None;
        }
        Fields::Unnamed(_) => {
            return Err(syn::Error::new(
                struct_name.span(),
                "Tuple/unnamed structs are not supported for #[audio_node] with parameters.",
            ));
        }
    }
    Ok(())
}

fn append_visualizer_field(
    input: &mut syn::ItemStruct,
    krate: &proc_macro2::TokenStream,
    struct_name: &syn::Ident,
) -> syn::Result<()> {
    let vis_field: syn::Field = syn::parse_quote! {
        #[doc(hidden)]
        pub __visualizer_output: #krate::graph::visualizer::VisualizerOutput
    };
    match &mut input.fields {
        Fields::Named(named) => {
            named.named.push(vis_field);
        }
        Fields::Unit => {
            let mut named_fields = syn::FieldsNamed {
                brace_token: syn::token::Brace::default(),
                named: syn::punctuated::Punctuated::new(),
            };
            named_fields.named.push(vis_field);
            input.fields = Fields::Named(named_fields);
            input.semi_token = None;
        }
        Fields::Unnamed(_) => {
            return Err(syn::Error::new(
                struct_name.span(),
                "Tuple/unnamed structs are not supported for #[visualizer(...)].",
            ));
        }
    }
    Ok(())
}

fn build_pass_through_tokens(
    input_ports: &[ast::PortInfo],
    output_ports: &[ast::PortInfo],
    can_auto_bypass: bool,
) -> proc_macro2::TokenStream {
    let mut current_in_idx_expr = quote! { 0 };
    let mut first_audio_in_idx_expr = None;
    for p in input_ports.iter().filter(|p| p.port) {
        if p.has_audio() {
            first_audio_in_idx_expr = Some(current_in_idx_expr);
            break;
        }
        let count_val = if let Some(ce) = &p.count {
            quote! { (#ce) }
        } else {
            quote! { 1 }
        };
        current_in_idx_expr = quote! { #current_in_idx_expr + #count_val };
    }

    let mut current_out_idx_expr = quote! { 0 };
    let mut first_audio_out_idx_expr = None;
    for p in output_ports {
        if p.has_audio() {
            first_audio_out_idx_expr = Some(current_out_idx_expr);
            break;
        }
        let count_val = if let Some(ce) = &p.count {
            quote! { (#ce) }
        } else {
            quote! { 1 }
        };
        current_out_idx_expr = quote! { #current_out_idx_expr + #count_val };
    }

    if let (Some(in_idx), Some(out_idx)) = (first_audio_in_idx_expr, first_audio_out_idx_expr) {
        quote! {
            if ctx.realtime_safety_checks && ctx.budget_exceeded_with_headroom(0.05) && self.can_auto_bypass() {
                let mut output_batch = self.create_output_batch(pool);
                if let ::core::option::Option::Some(val) = inputs.take(#in_idx) {
                    output_batch.set(#out_idx, val, pool);
                }
                inputs.return_to_pool(pool);
                return output_batch;
            }
        }
    } else if can_auto_bypass {
        quote! {
            if ctx.realtime_safety_checks && ctx.budget_exceeded_with_headroom(0.05) && self.can_auto_bypass() {
                let output_batch = self.create_output_batch(pool);
                inputs.return_to_pool(pool);
                return output_batch;
            }
        }
    } else {
        quote! {}
    }
}
