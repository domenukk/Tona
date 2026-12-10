//! Token generation for `#[audio_node]` constants, parameters, grids, groups, and `NodeState`.

use quote::{format_ident, quote};

use crate::{
    ast::{
        DataTypeKind, GroupInfo, GroupPortInfo, ParameterGridInfo, ParameterInfo, PortInfo,
        expr_to_usize,
    },
    generate::{CratePath, data_type_tokens, safe_field_ident, to_screaming_snake},
};

/// Emits the upper bound expression, deriving enum maxima from `ParamEnum::COUNT` when no explicit
/// `max = ...` was written.
fn param_max_tokens<T: quote::ToTokens>(
    krate: &proc_macro2::TokenStream,
    enum_type: Option<&T>,
    has_explicit_max: bool,
    max: f32,
) -> proc_macro2::TokenStream {
    if let (Some(ty), false) = (enum_type, has_explicit_max) {
        quote! { ((<#ty as #krate::graph::ParamEnum>::COUNT.saturating_sub(1)) as f32) }
    } else {
        quote! { #max }
    }
}

pub fn generate_port_consts(
    input_ports: &[PortInfo],
    output_ports: &[PortInfo],
) -> (Vec<proc_macro2::TokenStream>, Vec<proc_macro2::TokenStream>) {
    let mut current_in_const_idx = 0;
    let input_consts: Vec<_> = input_ports
        .iter()
        .filter(|port| port.port)
        .map(|port| {
            let safe_name = port.name.strip_prefix("r#").unwrap_or(&port.name);
            let const_name = format_ident!("INPUT_{}", to_screaming_snake(safe_name));
            let doc = format!("Compile-time index of the `{}` input port.", port.name);
            let i = current_in_const_idx;
            current_in_const_idx += port.count.as_ref().and_then(expr_to_usize).unwrap_or(1);
            quote! {
                #[doc = #doc]
                pub const #const_name: usize = #i;
            }
        })
        .collect();

    let mut current_out_const_idx = 0;
    let output_consts: Vec<_> = output_ports
        .iter()
        .map(|port| {
            let safe_name = port.name.strip_prefix("r#").unwrap_or(&port.name);
            let const_name = format_ident!("OUTPUT_{}", to_screaming_snake(safe_name));
            let doc = format!("Compile-time index of the `{}` output port.", port.name);
            let i = current_out_const_idx;
            current_out_const_idx += port.count.as_ref().and_then(expr_to_usize).unwrap_or(1);
            quote! {
                #[doc = #doc]
                pub const #const_name: usize = #i;
            }
        })
        .collect();

    (input_consts, output_consts)
}

pub struct ParamCodegen {
    pub name_consts: Vec<proc_macro2::TokenStream>,
    pub idx_consts: Vec<proc_macro2::TokenStream>,
    pub idx_match_arms: Vec<proc_macro2::TokenStream>,
    pub set_fast_arms: Vec<proc_macro2::TokenStream>,
    pub get_fast_arms: Vec<proc_macro2::TokenStream>,
    pub snapshot_fields: Vec<proc_macro2::TokenStream>,
    pub enum_accessors: Vec<proc_macro2::TokenStream>,
}

pub fn generate_param_codegen(
    krate: &proc_macro2::TokenStream,
    parameters: &[ParameterInfo],
) -> ParamCodegen {
    let name_consts = parameters
        .iter()
        .map(|p| {
            let safe_name = p.name.strip_prefix("r#").unwrap_or(&p.name);
            let const_name = format_ident!("PARAM_{}", to_screaming_snake(safe_name));
            let name = &p.name;
            let doc = format!(
                "`&'static str` name for the `{}` parameter. Use for zero-alloc UI bindings.",
                p.name
            );
            quote! {
                #[doc = #doc]
                pub const #const_name: &'static str = #name;
            }
        })
        .collect();

    let idx_consts = parameters
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let safe_name = p.name.strip_prefix("r#").unwrap_or(&p.name);
            let const_name = format_ident!("PARAM_IDX_{}", to_screaming_snake(safe_name));
            let idx = i as u32;
            let doc = format!(
                "Integer index for `{}`. Use with `set_parameter_fast()` / `get_parameter_fast()`.",
                p.name
            );
            quote! {
                #[doc = #doc]
                pub const #const_name: u32 = #idx;
            }
        })
        .collect();

    let idx_match_arms = parameters
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let name = &p.name;
            let idx = i as u32;
            quote! { #name => ::core::option::Option::Some(#idx), }
        })
        .collect();

    let set_fast_arms = parameters
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let idx = i as u32;
            let field = safe_field_ident(&p.name);
            let min = p.min;
            let max = param_max_tokens(krate, p.enum_type.as_ref(), p.has_explicit_max, p.max);
            quote! {
                #idx => if value.is_finite() {
                    self.#field = #krate::graph::param::ListedRange::new(#min, #max).apply(value);
                },
            }
        })
        .collect();

    let get_fast_arms = parameters
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let idx = i as u32;
            let field = safe_field_ident(&p.name);
            quote! { #idx => self.#field, }
        })
        .collect();

    let snapshot_fields = parameters
        .iter()
        .map(|p| {
            let field = safe_field_ident(&p.name);
            quote! { self.#field }
        })
        .collect();

    let enum_accessors = parameters
        .iter()
        .filter_map(|p| {
            let ty = p.enum_type.as_ref()?;
            let safe_name = p.name.strip_prefix("r#").unwrap_or(&p.name);
            let accessor_ident = format_ident!("{safe_name}_enum");
            let field_ident = safe_field_ident(&p.name);
            let doc = format!(
                "Returns the current `{}` parameter value decoded as [`{}`].",
                safe_name,
                quote!(#ty)
            );
            Some(quote! {
                #[doc = #doc]
                #[inline]
                #[must_use]
                pub fn #accessor_ident(&self) -> #ty {
                    <#ty as #krate::graph::ParamEnum>::from_param(self.#field_ident)
                }
            })
        })
        .collect();

    ParamCodegen {
        name_consts,
        idx_consts,
        idx_match_arms,
        set_fast_arms,
        get_fast_arms,
        snapshot_fields,
        enum_accessors,
    }
}

pub struct GridCodegen {
    pub param_defs_logic: proc_macro2::TokenStream,
    pub set_logic: proc_macro2::TokenStream,
    pub get_logic: proc_macro2::TokenStream,
    pub set_fast_logic: proc_macro2::TokenStream,
    pub get_fast_logic: proc_macro2::TokenStream,
    pub param_index_logic: proc_macro2::TokenStream,
}

pub fn generate_grid_codegen(
    krate: &proc_macro2::TokenStream,
    parameter_grid: Option<&ParameterGridInfo>,
    static_param_count: usize,
) -> GridCodegen {
    let param_defs_logic = if let Some(g) = parameter_grid {
        let rows = g.rows;
        let cols = g.cols;
        let prefix = &g.prefix;
        let label_template = &g.label_template;
        let min = g.min;
        let max = g.max;
        let default = g.default;
        quote! {
            for r in 0..#rows {
                for c in 0..#cols {
                    let name = #krate::alloc::format!("{}{}_{}", #prefix, r, c);
                    let label = #label_template
                        .replace("{row}", &#krate::alloc::string::ToString::to_string(&(r + 1)))
                        .replace("{col}", &#krate::alloc::string::ToString::to_string(&(c + 1)));
                    params.push(
                        #krate::graph::ParameterDefinition::new(
                            name, label, #min, #max, #default,
                        )
                    );
                }
            }
        }
    } else {
        quote! {}
    };

    let set_logic = if let Some(g) = parameter_grid {
        let field = format_ident!("{}", g.field);
        let prefix = &g.prefix;
        let rows = g.rows;
        let cols = g.cols;
        let min = g.min;
        let max = g.max;
        quote! {
            if let ::core::option::Option::Some(stripped) = name.strip_prefix(#prefix) {
                if let ::core::option::Option::Some(pos) = stripped.find('_') {
                    if let (::core::result::Result::Ok(r), ::core::result::Result::Ok(c)) =
                        (stripped[..pos].parse::<usize>(), stripped[pos + 1..].parse::<usize>())
                    {
                        if r < #rows && c < #cols && v.is_finite() {
                            self.#field[r][c] = #krate::graph::param::ListedRange::new(#min, #max).apply(v);
                            return;
                        }
                    }
                } else {
                    return;
                }
            }
        }
    } else {
        quote! {}
    };

    let get_logic = if let Some(g) = parameter_grid {
        let field = format_ident!("{}", g.field);
        let prefix = &g.prefix;
        let rows = g.rows;
        let cols = g.cols;
        quote! {
            let stripped = name.strip_prefix(#prefix)?;
            let pos = stripped.find('_')?;
            let r = match stripped[..pos].parse::<usize>() {
                ::core::result::Result::Ok(val) => val,
                ::core::result::Result::Err(_non_numeric_row) => return ::core::option::Option::None,
            };
            let c = match stripped[pos + 1..].parse::<usize>() {
                ::core::result::Result::Ok(val) => val,
                ::core::result::Result::Err(_non_numeric_col) => return ::core::option::Option::None,
            };
            if r < #rows && c < #cols {
                return ::core::option::Option::Some(#krate::graph::DataValue::Control(self.#field[r][c]));
            }
        }
    } else {
        quote! {}
    };

    let set_fast_logic = if let Some(g) = parameter_grid {
        let field = format_ident!("{}", g.field);
        let cols = g.cols;
        let total = g.rows * g.cols;
        let base = static_param_count;
        let min = g.min;
        let max = g.max;
        quote! {
            let grid_local = idx.wrapping_sub(#base as u32) as usize;
            if grid_local < #total && value.is_finite() {
                self.#field[grid_local / #cols][grid_local % #cols] =
                    #krate::graph::param::ListedRange::new(#min, #max).apply(value);
            }
        }
    } else {
        quote! {}
    };

    let get_fast_logic = if let Some(g) = parameter_grid {
        let field = format_ident!("{}", g.field);
        let cols = g.cols;
        let total = g.rows * g.cols;
        let base = static_param_count;
        quote! {
            let grid_local = idx.wrapping_sub(#base as u32) as usize;
            if grid_local < #total {
                return self.#field[grid_local / #cols][grid_local % #cols];
            }
        }
    } else {
        quote! {}
    };

    let param_index_logic = if let Some(g) = parameter_grid {
        let prefix = &g.prefix;
        let rows = g.rows;
        let cols = g.cols;
        let base = static_param_count as u32;
        quote! {
            let stripped = name.strip_prefix(#prefix)?;
            let pos = stripped.find('_')?;
            let r = match stripped[..pos].parse::<usize>() {
                ::core::result::Result::Ok(val) => val,
                ::core::result::Result::Err(_non_numeric_row) => return ::core::option::Option::None,
            };
            let c = match stripped[pos + 1..].parse::<usize>() {
                ::core::result::Result::Ok(val) => val,
                ::core::result::Result::Err(_non_numeric_col) => return ::core::option::Option::None,
            };
            if r < #rows && c < #cols {
                return ::core::option::Option::Some(#base + (r * #cols + c) as u32);
            }
        }
    } else {
        quote! {}
    };

    GridCodegen {
        param_defs_logic,
        set_logic,
        get_logic,
        set_fast_logic,
        get_fast_logic,
        param_index_logic,
    }
}

pub fn generate_input_accessors(
    krate: &proc_macro2::TokenStream,
    input_ports: &[PortInfo],
) -> Vec<proc_macro2::TokenStream> {
    let mut running_idx: usize = 0;
    input_ports
        .iter()
        .filter(|port| port.port)
        .flat_map(|port| {
            let i = running_idx;
            running_idx += port.count.as_ref().and_then(expr_to_usize).unwrap_or(1);

            let base_name = &port.name;
            let doc = &port.doc;
            let mut accessors = Vec::new();
            let has_any = port.has_any();
            let fn_name = format_ident!("input_{}", base_name.replace("r#", ""));

            if let Some(pm) = port.param.as_ref() {
                let field = safe_field_ident(base_name);
                let min = pm.min;
                let max = param_max_tokens(krate, pm.enum_type.as_ref(), pm.has_explicit_max, pm.max);
                accessors.push(quote! {
                    #[doc = #doc]
                    #[inline(always)]
                    pub fn #fn_name(&self, inputs: &#krate::graph::DataBatch) -> f32 {
                        let raw = inputs.get(#i)
                            .and_then(#krate::graph::DataValue::as_control)
                            .filter(|v| v.is_finite())
                            .unwrap_or(self.#field);
                        #krate::graph::param::ListedRange::new(#min, #max).apply(raw)
                    }
                });
            } else if (port.types.len() > 1) || has_any {
                accessors.push(quote! {
                    #[doc = #doc]
                    #[inline(always)]
                    pub fn #fn_name(inputs: &#krate::graph::DataBatch) -> ::core::option::Option<&#krate::graph::DataValue> {
                        inputs.get(#i)
                    }
                });
            } else {
                let primary = port.types.first().copied().unwrap_or(DataTypeKind::Control);
                match primary {
                    DataTypeKind::Audio => accessors.push(quote! {
                        #[doc = #doc]
                        #[inline(always)]
                        pub fn #fn_name<'a>(inputs: &'a #krate::graph::DataBatch) -> ::core::option::Option<&'a #krate::graph::AudioBuffer> {
                            inputs.get(#i).and_then(#krate::graph::DataValue::as_audio)
                        }
                    }),
                    DataTypeKind::Midi => accessors.push(quote! {
                        #[doc = #doc]
                        #[inline(always)]
                        pub fn #fn_name<'a>(inputs: &'a #krate::graph::DataBatch) -> ::core::option::Option<&'a #krate::buffer_pool::PooledBuffer<#krate::events::TimedMidiEvent>> {
                            inputs.get(#i).and_then(#krate::graph::DataValue::as_midi)
                        }
                    }),
                    DataTypeKind::Asset => accessors.push(quote! {
                        #[doc = #doc]
                        #[inline(always)]
                        pub fn #fn_name<'a>(inputs: &'a #krate::graph::DataBatch) -> ::core::option::Option<&'a #krate::alloc::sync::Arc<#krate::alloc::vec::Vec<f32>>> {
                            inputs.get(#i).and_then(#krate::graph::DataValue::as_asset)
                        }
                    }),
                    DataTypeKind::MemoryBuffer => accessors.push(quote! {
                        #[doc = #doc]
                        #[inline(always)]
                        pub fn #fn_name<'a>(inputs: &'a #krate::graph::DataBatch) -> ::core::option::Option<&'a #krate::alloc::sync::Arc<#krate::spin::Mutex<#krate::alloc::vec::Vec<f32>>>> {
                            inputs.get(#i).and_then(#krate::graph::DataValue::as_memory_buffer)
                        }
                    }),
                    DataTypeKind::Automation => accessors.push(quote! {
                        #[doc = #doc]
                        #[inline(always)]
                        pub fn #fn_name<'a>(inputs: &'a #krate::graph::DataBatch) -> ::core::option::Option<&'a #krate::graph::AutomationBuffer> {
                            inputs.get(#i).and_then(#krate::graph::DataValue::as_automation)
                        }
                    }),
                    DataTypeKind::Control | DataTypeKind::Any => {
                        accessors.push(quote! {
                            #[doc = #doc]
                            #[inline(always)]
                            pub fn #fn_name(inputs: &#krate::graph::DataBatch) -> ::core::option::Option<f32> {
                                inputs.get(#i)
                                    .and_then(#krate::graph::DataValue::as_control)
                                    .filter(|v| v.is_finite())
                            }
                        });
                    }
                }
            }
            accessors
        })
        .collect()
}

pub fn generate_port_def_tokens(
    krate: &proc_macro2::TokenStream,
    ports: &[PortInfo],
    direction: &str,
) -> Vec<proc_macro2::TokenStream> {
    ports
        .iter()
        .filter(|port| port.port)
        .map(|port| {
            let name = port.name.strip_prefix("r#").unwrap_or(&port.name);
            let types: Vec<_> = port
                .types
                .iter()
                .map(|&t| data_type_tokens(krate, t))
                .collect();
            let port_type = if port.required {
                quote! { #krate::graph::PortType::Mandatory }
            } else {
                quote! { #krate::graph::PortType::Optional }
            };
            let doc = &port.doc;
            let dir_field = format_ident!("{direction}s");
            if let Some(count_expr) = &port.count {
                quote! {
                    for i in 0..(#count_expr) {
                        def.#dir_field.push(#krate::graph::PortDefinition::new(
                            #krate::alloc::format!("{}{}", #name, i),
                            #krate::alloc::vec![#(#types.clone()),*],
                            #port_type,
                            #krate::alloc::format!("{} {}", #doc, i)
                        ));
                    }
                }
            } else {
                quote! {
                    def.#dir_field.push(#krate::graph::PortDefinition::new(
                        #name,
                        #krate::alloc::vec![#(#types),*],
                        #port_type,
                        #doc,
                    ));
                }
            }
        })
        .collect()
}

pub fn generate_static_param_tokens(
    krate: &proc_macro2::TokenStream,
    parameters: &[ParameterInfo],
) -> Vec<proc_macro2::TokenStream> {
    parameters
        .iter()
        .map(|p| {
            let name = &p.name;
            let label = &p.label;
            let min = p.min;
            let max_tokens = if let (Some(ty), false) = (&p.enum_type, p.has_explicit_max) {
                quote! {
                    ((<#ty as #krate::graph::ParamEnum>::COUNT.saturating_sub(1)) as f32)
                }
            } else {
                let max = p.max;
                quote! { #max }
            };
            let default = p.default;
            let unit = &p.unit;
            let doc = &p.doc;
            let mut chain = quote! {
                #krate::graph::ParameterDefinition::new(#name, #label, #min, #max_tokens, #default)
            };
            if !unit.is_empty() {
                chain = quote! { #chain.with_unit(#unit) };
            }
            if !doc.is_empty() {
                chain = quote! { #chain.with_doc(#doc) };
            }
            if let Some(ty) = &p.enum_type {
                chain = quote! { #chain.with_param_enum::<#ty>() };
            } else if !p.enum_labels.is_empty() {
                let labels = &p.enum_labels;
                chain = quote! {
                    #chain.as_enum(#krate::alloc::vec![#(#krate::alloc::string::String::from(#labels)),*])
                };
            } else if p.integer {
                chain = quote! { #chain.as_integer() };
            }
            chain
        })
        .collect()
}

pub struct GroupCodegen {
    pub def_logic: proc_macro2::TokenStream,
    pub param_logic: proc_macro2::TokenStream,
    pub set_logic: proc_macro2::TokenStream,
    pub get_logic: proc_macro2::TokenStream,
}

pub fn generate_group_codegen(
    krate: &proc_macro2::TokenStream,
    group: Option<&GroupInfo>,
    group_ports: &[GroupPortInfo],
) -> GroupCodegen {
    let def_logic = if let Some(g) = group {
        let count_expr = &g.count_expr;
        let group_name = &g.name;
        let port_loops: Vec<_> = group_ports
            .iter()
            .filter(|gp| gp.port)
            .map(|gp| {
                let dtype = data_type_tokens(krate, gp.port_type);
                let prefix = &gp.prefix;
                let doc_base = &gp.doc;
                quote! {
                    for i in 0..count {
                        def.inputs.push(#krate::graph::PortDefinition::new(
                            #krate::alloc::format!("{}{}", #prefix, i),
                            #krate::alloc::vec![#dtype],
                            #krate::graph::PortType::Optional,
                            #krate::alloc::format!("{} {}.", #doc_base, i),
                        ).with_group(#group_name, i));
                    }
                }
            })
            .collect();
        quote! {
            let count = #count_expr;
            #(#port_loops)*
        }
    } else {
        quote! {}
    };

    let param_logic = if let Some(g) = group {
        let count_expr = &g.count_expr;
        let group_name = &g.name;
        let param_loops: Vec<_> = group_ports
            .iter()
            .filter_map(|gp| {
                let info = gp.param.as_ref()?;
                let param_name = &gp.name;
                let label = &info.label;
                let min = info.min;
                let max = info.max;
                let default = info.default;
                Some(quote! {
                    for i in 0..count {
                        params.push(#krate::graph::ParameterDefinition::new(
                            #krate::alloc::format!("{}{}", #param_name, i),
                            #krate::alloc::format!("{} {}", #label, i),
                            #min, #max, #default,
                        ).with_group(#group_name, i));
                    }
                })
            })
            .collect();
        quote! {
            let count = #count_expr;
            #(#param_loops)*
        }
    } else {
        quote! {}
    };

    let set_arms: Vec<_> = group_ports
        .iter()
        .filter_map(|gp| {
            let info = gp.param.as_ref()?;
            let param_prefix = &gp.name;
            let port_prefix = &gp.prefix;
            let field_ident = format_ident!("{}", info.field);
            let min = info.min;
            let max = info.max;
            Some(quote! {
                if let ::core::option::Option::Some(stripped) = name
                    .strip_prefix(#port_prefix)
                    .or_else(|| name.strip_prefix(#param_prefix))
                {
                    let parsed_idx = match stripped.parse::<usize>() {
                        ::core::result::Result::Ok(idx) => ::core::option::Option::Some(idx),
                        ::core::result::Result::Err(_non_numeric) => ::core::option::Option::None,
                    };
                    if let ::core::option::Option::Some(idx) = parsed_idx {
                        if idx < self.#field_ident.len() && v.is_finite() {
                            self.#field_ident[idx] =
                                #krate::graph::param::ListedRange::new(#min, #max).apply(v);
                            return;
                        }
                    }
                }
            })
        })
        .collect();
    let set_logic = quote! { #(#set_arms)* };

    let get_arms: Vec<_> = group_ports
        .iter()
        .filter_map(|gp| {
            let info = gp.param.as_ref()?;
            let param_prefix = &gp.name;
            let port_prefix = &gp.prefix;
            let field_ident = format_ident!("{}", info.field);
            Some(quote! {
                if let ::core::option::Option::Some(stripped) = name
                    .strip_prefix(#port_prefix)
                    .or_else(|| name.strip_prefix(#param_prefix))
                {
                    let parsed_idx = match stripped.parse::<usize>() {
                        ::core::result::Result::Ok(idx) => ::core::option::Option::Some(idx),
                        ::core::result::Result::Err(_non_numeric) => ::core::option::Option::None,
                    };
                    if let ::core::option::Option::Some(idx) = parsed_idx {
                        if idx < self.#field_ident.len() {
                            return ::core::option::Option::Some(#krate::graph::DataValue::Control(self.#field_ident[idx]));
                        }
                    }
                }
            })
        })
        .collect();
    let get_logic = quote! { #(#get_arms)* };

    GroupCodegen {
        def_logic,
        param_logic,
        set_logic,
        get_logic,
    }
}

pub fn generate_state_struct(
    krate_info: &CratePath,
    struct_name: &syn::Ident,
    node_name: &str,
    parameters: &[ParameterInfo],
    manual_state: bool,
) -> (proc_macro2::TokenStream, proc_macro2::TokenStream) {
    if manual_state {
        return (quote! {}, quote! {});
    }

    let krate = &krate_info.tokens;
    let serde_crate_attr = &krate_info.serde_crate_attr;

    let base_name = struct_name.to_string();
    let stripped = base_name.strip_suffix("Node").unwrap_or(&base_name);
    let state_struct_name = format_ident!("{stripped}State");

    let state_fields: Vec<_> = parameters
        .iter()
        .map(|p| {
            let f = safe_field_ident(&p.name);
            quote! { pub #f: f32, }
        })
        .collect();

    let state_defaults: Vec<_> = parameters
        .iter()
        .map(|p| {
            let f = safe_field_ident(&p.name);
            let d = p.default;
            quote! { #f: #d, }
        })
        .collect();

    let mut state_set_fast_arms = Vec::new();
    let mut state_get_fast_arms = Vec::new();
    let mut state_idx_match_arms = Vec::new();
    for (i, p) in parameters.iter().enumerate() {
        let f = safe_field_ident(&p.name);
        let n = &p.name;
        let idx = i as u32;
        let min = p.min;
        let max = param_max_tokens(krate, p.enum_type.as_ref(), p.has_explicit_max, p.max);
        state_set_fast_arms.push(quote! {
            #idx => if value.is_finite() {
                self.#f = #krate::graph::param::ListedRange::new(#min, #max).apply(value);
            },
        });
        state_get_fast_arms.push(quote! { #idx => ::core::option::Option::Some(self.#f), });
        state_idx_match_arms.push(quote! { #n => ::core::option::Option::Some(#idx), });
    }

    let state_struct_def = quote! {
        #[derive(Debug, Clone, #krate::serde::Serialize, #krate::serde::Deserialize)]
        #[serde(default, crate = #serde_crate_attr)]
        pub struct #state_struct_name { #(#state_fields)* }
        impl ::core::default::Default for #state_struct_name {
            fn default() -> Self {
                Self { #(#state_defaults)* }
            }
        }
    };

    let node_state_impl = quote! {
        #krate::impl_node_state!(#state_struct_name, #node_name, {
            fn parameter_index(&self, name: &str) -> ::core::option::Option<u32> {
                match name {
                    #(#state_idx_match_arms)*
                    _ => ::core::option::Option::None,
                }
            }
            fn set_parameter_fast(&mut self, idx: u32, value: f32) {
                if !value.is_finite() {
                    return;
                }
                match idx {
                    #(#state_set_fast_arms)*
                    _ => {}
                }
            }
            fn get_parameter_fast(&self, idx: u32) -> ::core::option::Option<f32> {
                match idx {
                    #(#state_get_fast_arms)*
                    _ => ::core::option::Option::None,
                }
            }
        });
    };

    (state_struct_def, node_state_impl)
}

pub fn generate_feedback_tokens(
    krate: &proc_macro2::TokenStream,
    parameters: &[ParameterInfo],
) -> Vec<proc_macro2::TokenStream> {
    parameters
        .iter()
        .enumerate()
        .filter(|(_, p)| p.display_feedback)
        .map(|(i, p)| {
            let f = safe_field_ident(&p.name);
            let n = &p.name;
            let idx = i as u32;
            quote! {
                if let ::core::option::Option::Some(queue) = ctx.status_queue {
                    let val = ctx.param(#idx, 0, self.#f);
                    if let ::core::result::Result::Err(e) = queue.push(#krate::status::StatusUpdate::ParameterDisplayValue {
                        node_id: ctx.node_id,
                        param_id: #krate::data_model::arranger::ParameterId::Custom(#krate::alloc::borrow::Cow::Borrowed(#n)),
                        value: val,
                    }) {
                        #krate::logging::debug!("Status queue full in macro generated feedback: {:?}", e);
                    }
                }
            }
        })
        .collect()
}
