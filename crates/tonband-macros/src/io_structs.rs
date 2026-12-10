//! `<Node>Inputs`, `<Node>OutputsWriter`, and `<Group>InputsIterator` code generation.

use quote::{format_ident, quote};

use crate::{
    ast::{DataTypeKind, GroupInfo, GroupPortInfo, PortInfo, expr_to_usize},
    generate::safe_field_ident,
};

pub struct NodeIoCodegen {
    pub node_inputs_struct_name: syn::Ident,
    pub node_outputs_writer_name: syn::Ident,
    pub node_inputs_def: proc_macro2::TokenStream,
    pub node_outputs_writer_def: proc_macro2::TokenStream,
    pub group_iterator_def: proc_macro2::TokenStream,
    pub group_input_init: proc_macro2::TokenStream,
    pub input_take_stmts: Vec<proc_macro2::TokenStream>,
    pub construct_input_fields: Vec<proc_macro2::TokenStream>,
    pub writer_init: Vec<proc_macro2::TokenStream>,
}

pub fn generate_node_io_structs(
    krate: &proc_macro2::TokenStream,
    struct_name: &syn::Ident,
    input_ports: &[PortInfo],
    output_ports: &[PortInfo],
    grp: Option<&GroupInfo>,
    group_ports_parsed: &[GroupPortInfo],
) -> NodeIoCodegen {
    let base_name_str = struct_name.to_string();
    let node_inputs_struct_name = format_ident!("{base_name_str}Inputs");
    let node_outputs_writer_name = format_ident!("{base_name_str}OutputsWriter");

    let static_input_fields: Vec<_> = input_ports
        .iter()
        .filter(|port| port.port || port.param.is_some())
        .map(|port| {
            let field_name = safe_field_ident(&port.name);
            let doc = &port.doc;
            if port.param.is_some() {
                quote! {
                    #[doc = #doc]
                    pub #field_name: #krate::graph::Param<'a>,
                }
            } else if (port.types.len() > 1) || port.has_any() {
                quote! {
                    #[doc = #doc]
                    pub #field_name: ::core::option::Option<#krate::graph::DataValue>,
                }
            } else {
                let primary = port.types.first().copied().unwrap_or(DataTypeKind::Control);
                match primary {
                    DataTypeKind::Audio => quote! {
                        #[doc = #doc]
                        pub #field_name: ::core::option::Option<#krate::graph::AudioBuffer>,
                    },
                    DataTypeKind::Midi => quote! {
                        #[doc = #doc]
                        pub #field_name: ::core::option::Option<#krate::buffer_pool::PooledBuffer<#krate::events::TimedMidiEvent>>,
                    },
                    DataTypeKind::Asset => quote! {
                        #[doc = #doc]
                        pub #field_name: ::core::option::Option<&'a #krate::alloc::sync::Arc<#krate::alloc::vec::Vec<f32>>>,
                    },
                    DataTypeKind::MemoryBuffer => quote! {
                        #[doc = #doc]
                        pub #field_name: ::core::option::Option<&'a #krate::alloc::sync::Arc<#krate::spin::Mutex<#krate::alloc::vec::Vec<f32>>>>,
                    },
                    DataTypeKind::Automation => quote! {
                        #[doc = #doc]
                        pub #field_name: ::core::option::Option<#krate::graph::AutomationBuffer>,
                    },
                    DataTypeKind::Control | DataTypeKind::Any => quote! {
                        #[doc = #doc]
                        pub #field_name: ::core::option::Option<f32>,
                    },
                }
            }
        })
        .collect();

    let mut current_input_idx = quote! { 0 };
    let mut current_param_idx: u32 = 0;
    let mut input_take_stmts: Vec<proc_macro2::TokenStream> = Vec::new();
    let construct_input_fields: Vec<_> = input_ports
        .iter()
        .map(|port| {
            let field_name = safe_field_ident(&port.name);
            let param_meta = port.param.as_ref().map(|pm| {
                let p_idx = current_param_idx;
                current_param_idx += 1;
                let max_tokens = if let (Some(ty), false) = (&pm.enum_type, pm.has_explicit_max) {
                    quote! {
                        ((<#ty as #krate::graph::ParamEnum>::COUNT.saturating_sub(1)) as f32)
                    }
                } else {
                    let m = pm.max;
                    quote! { #m }
                };
                (p_idx, pm.min, max_tokens)
            });

            if !port.port {
                if let Some((p_idx, min, max)) = param_meta {
                    let fallback = safe_field_ident(&port.name);
                    return quote! {
                        #field_name: if let ::core::option::Option::Some(slice) = ctx.param_slice(#p_idx) {
                            #krate::graph::Param::modulated(slice, self.#fallback, #min, #max)
                        } else {
                            #krate::graph::Param::constant(self.#fallback)
                                .limited_to(#krate::graph::param::ListedRange::new(#min, #max))
                        },
                    };
                }
                return quote! {};
            }

            let has_audio = port.has_audio();
            let count_val = if let Some(ce) = &port.count {
                quote! { (#ce) }
            } else {
                quote! { 1 }
            };
            let i = current_input_idx.clone();
            current_input_idx = quote! { #current_input_idx + #count_val };
            let count = port.count.as_ref().and_then(expr_to_usize).unwrap_or(1);

            if count > 1 {
                quote! {}
            } else if let Some((p_idx, min, max)) = param_meta {
                let fallback = safe_field_ident(&port.name);
                let local_var = format_ident!("__input_{}", port.name.replace("r#", ""));
                if has_audio {
                    quote! {
                        #field_name: {
                            let #local_var = _static_inputs.get(#i);
                            if let ::core::option::Option::Some(buf) = #local_var.and_then(#krate::graph::DataValue::as_audio) {
                                #krate::graph::Param::from_audio_buffer(buf)
                            } else if let ::core::option::Option::Some(v) = #local_var.and_then(#krate::graph::DataValue::as_control).filter(|v| v.is_finite()) {
                                #krate::graph::Param::constant(v)
                                    .limited_to(#krate::graph::param::ListedRange::new(#min, #max))
                            } else if let ::core::option::Option::Some(slice) = ctx.param_slice(#p_idx) {
                                #krate::graph::Param::modulated(slice, self.#fallback, #min, #max)
                            } else {
                                #krate::graph::Param::constant(self.#fallback)
                                    .limited_to(#krate::graph::param::ListedRange::new(#min, #max))
                            }
                        },
                    }
                } else {
                    quote! {
                        #field_name: {
                            let #local_var = _static_inputs.get(#i)
                                .and_then(#krate::graph::DataValue::as_control)
                                .filter(|v| v.is_finite());
                            if let ::core::option::Option::Some(v) = #local_var {
                                #krate::graph::Param::constant(v)
                                    .limited_to(#krate::graph::param::ListedRange::new(#min, #max))
                            } else if let ::core::option::Option::Some(slice) = ctx.param_slice(#p_idx) {
                                #krate::graph::Param::modulated(slice, self.#fallback, #min, #max)
                            } else {
                                #krate::graph::Param::constant(self.#fallback)
                                    .limited_to(#krate::graph::param::ListedRange::new(#min, #max))
                            }
                        },
                    }
                }
            } else if (port.types.len() > 1) || port.has_any() {
                let taken_var = format_ident!("__taken_{}", port.name.replace("r#", ""));
                input_take_stmts.push(quote! { let #taken_var = inputs.take(#i); });
                quote! { #field_name: #taken_var, }
            } else {
                let primary = port.types.first().copied().unwrap_or(DataTypeKind::Control);
                match primary {
                    DataTypeKind::Audio => {
                        let taken_var = format_ident!("__taken_{}", port.name.replace("r#", ""));
                        input_take_stmts
                            .push(quote! { let #taken_var = inputs.take_audio(#i, pool); });
                        quote! { #field_name: #taken_var, }
                    }
                    DataTypeKind::Midi => {
                        let taken_var = format_ident!("__taken_{}", port.name.replace("r#", ""));
                        input_take_stmts
                            .push(quote! { let #taken_var = inputs.take_midi(#i, pool); });
                        quote! { #field_name: #taken_var, }
                    }
                    DataTypeKind::Automation => {
                        let taken_var = format_ident!("__taken_{}", port.name.replace("r#", ""));
                        input_take_stmts
                            .push(quote! { let #taken_var = inputs.take_automation(#i, pool); });
                        quote! { #field_name: #taken_var, }
                    }
                    DataTypeKind::Asset => quote! {
                        #field_name: _static_inputs.get(#i).and_then(#krate::graph::DataValue::as_asset),
                    },
                    DataTypeKind::MemoryBuffer => quote! {
                        #field_name: _static_inputs.get(#i).and_then(#krate::graph::DataValue::as_memory_buffer),
                    },
                    DataTypeKind::Control | DataTypeKind::Any => quote! {
                        #field_name: _static_inputs.get(#i).and_then(#krate::graph::DataValue::as_control).filter(|v| v.is_finite()),
                    },
                }
            }
        })
        .collect();

    let mut running_output_idx = quote! { 0 };
    let mut writer_fields = Vec::new();
    let mut writer_init = Vec::new();

    let static_output_methods: Vec<_> = output_ports
        .iter()
        .enumerate()
        .map(|(i, port)| {
            let field_ident = format_ident!("port_{i}_idx");
            writer_fields.push(quote! { #field_ident: usize });
            let start_idx_expr = running_output_idx.clone();
            writer_init.push(quote! { #field_ident: #start_idx_expr });

            let count_val = if let Some(ce) = &port.count {
                quote! { (#ce) }
            } else {
                quote! { 1 }
            };
            running_output_idx = quote! { #running_output_idx + #count_val };

            let method_name = format_ident!("set_{}", port.name.replace("r#", ""));
            let doc = format!("Sets output for {}.", port.name);

            if port.count.is_some() {
                quote! {
                    #[doc = #doc]
                    #[inline(always)]
                    pub fn #method_name<T: ::core::convert::Into<#krate::graph::DataValue>>(&mut self, idx: usize, val: T, pool: &mut #krate::graph::AudioBufferPool) {
                        self.batch.set(self.#field_ident + idx, val.into(), pool);
                    }
                }
            } else {
                quote! {
                    #[doc = #doc]
                    #[inline(always)]
                    pub fn #method_name<T: ::core::convert::Into<#krate::graph::DataValue>>(&mut self, val: T, pool: &mut #krate::graph::AudioBufferPool) {
                        self.batch.set(self.#field_ident, val.into(), pool);
                    }
                }
            }
        })
        .collect();

    let (group_input_struct_field, group_input_init, group_iterator_def) =
        generate_group_iterator_tokens(krate, grp, group_ports_parsed);

    let node_inputs_def = quote! {
        pub struct #node_inputs_struct_name<'a> {
            #(#static_input_fields)*
            #group_input_struct_field
            pub _marker: ::core::marker::PhantomData<&'a ()>,
        }
    };

    let node_outputs_writer_def = quote! {
        pub struct #node_outputs_writer_name<'a> {
            pub batch: &'a mut #krate::graph::DataBatch,
            #(#writer_fields),*
        }
        impl<'a> #node_outputs_writer_name<'a> {
            #(#static_output_methods)*
        }
    };

    NodeIoCodegen {
        node_inputs_struct_name,
        node_outputs_writer_name,
        node_inputs_def,
        node_outputs_writer_def,
        group_iterator_def,
        group_input_init,
        input_take_stmts,
        construct_input_fields,
        writer_init,
    }
}

fn generate_group_iterator_tokens(
    krate: &proc_macro2::TokenStream,
    grp: Option<&GroupInfo>,
    group_ports_parsed: &[GroupPortInfo],
) -> (
    proc_macro2::TokenStream,
    proc_macro2::TokenStream,
    proc_macro2::TokenStream,
) {
    let Some(grp) = grp else {
        return (quote! {}, quote! {}, quote! {});
    };

    let active_group_ports: Vec<&GroupPortInfo> =
        group_ports_parsed.iter().filter(|gp| gp.port).collect();
    let group_name_upper = {
        let mut c = grp.name.chars();
        match c.next() {
            Some(ch) => ch.to_uppercase().to_string() + c.as_str(),
            None => String::new(),
        }
    };
    let struct_name_inputs = format_ident!("{group_name_upper}Inputs");
    let count_expr = &grp.count_expr;
    let iter_name = format_ident!("{struct_name_inputs}Iterator");
    let grp_field_name = safe_field_ident(&grp.name);

    let iter_fields: Vec<_> = active_group_ports
        .iter()
        .map(|gp| {
            let field_name = safe_field_ident(&gp.name);
            let doc = format!("{} for this group instance.", gp.doc);
            match gp.port_type {
                DataTypeKind::Audio => quote! {
                    #[doc = #doc]
                    pub #field_name: ::core::option::Option<#krate::graph::AudioBuffer>,
                },
                DataTypeKind::Midi => quote! {
                    #[doc = #doc]
                    pub #field_name: ::core::option::Option<#krate::buffer_pool::PooledBuffer<#krate::events::TimedMidiEvent>>,
                },
                DataTypeKind::Asset => quote! {
                    #[doc = #doc]
                    pub #field_name: ::core::option::Option<&'a #krate::alloc::sync::Arc<#krate::alloc::vec::Vec<f32>>>,
                },
                DataTypeKind::MemoryBuffer => quote! {
                    #[doc = #doc]
                    pub #field_name: ::core::option::Option<&'a #krate::alloc::sync::Arc<#krate::spin::Mutex<#krate::alloc::vec::Vec<f32>>>>,
                },
                DataTypeKind::Automation => quote! {
                    #[doc = #doc]
                    pub #field_name: ::core::option::Option<#krate::graph::AutomationBuffer>,
                },
                DataTypeKind::Any => quote! {
                    #[doc = #doc]
                    pub #field_name: ::core::option::Option<#krate::graph::DataValue>,
                },
                DataTypeKind::Control => quote! {
                    #[doc = #doc]
                    pub #field_name: ::core::option::Option<f32>,
                },
            }
        })
        .collect();

    let field_assignments: Vec<_> = active_group_ports
        .iter()
        .enumerate()
        .map(|(g_idx, gp)| {
            let field_name = safe_field_ident(&gp.name);
            let checked_slot_expr = quote! {
                (#g_idx as usize)
                    .checked_mul(self.count)
                    .and_then(|base| base.checked_add(i))
                    .filter(|&slot| slot < self.group_len)
            };
            match gp.port_type {
                DataTypeKind::Audio => quote! {
                    #field_name: {
                        if let ::core::option::Option::Some(rel_slot) = #checked_slot_expr {
                            // SAFETY: `(#g_idx, i)` with `i < self.count` and `rel_slot < self.group_len`
                            // indexes a unique slot in `__group_inputs` disjoint from all other iterations.
                            let slot_ptr = unsafe { self.group_ptr.add(rel_slot) };
                            // SAFETY: `slot_ptr` is valid, aligned, and uniquely accessed here.
                            if unsafe { ::core::matches!(&*slot_ptr, #krate::graph::DataValue::Audio(_)) } {
                                // SAFETY: Replaces `Audio` slot in-place; mismatched variants stay in `inputs` for `return_to_pool`.
                                let mut taken = unsafe { ::core::mem::replace(&mut *slot_ptr, #krate::graph::DataValue::None) };
                                taken.sanitize_non_finite_in_batch();
                                match taken {
                                    #krate::graph::DataValue::Audio(buf) => ::core::option::Option::Some(buf),
                                    _ => ::core::option::Option::None,
                                }
                            } else {
                                ::core::option::Option::None
                            }
                        } else {
                            ::core::option::Option::None
                        }
                    },
                },
                DataTypeKind::Midi => quote! {
                    #field_name: {
                        if let ::core::option::Option::Some(rel_slot) = #checked_slot_expr {
                            // SAFETY: `(#g_idx, i)` with `rel_slot < self.group_len` indexes a disjoint slot in `__group_inputs`.
                            let slot_ptr = unsafe { self.group_ptr.add(rel_slot) };
                            // SAFETY: `slot_ptr` is valid, aligned, and uniquely accessed here.
                            if unsafe { ::core::matches!(&*slot_ptr, #krate::graph::DataValue::Midi(_)) } {
                                // SAFETY: Replaces `Midi` slot in-place; mismatched variants stay in `inputs` for `return_to_pool`.
                                let taken = unsafe { ::core::mem::replace(&mut *slot_ptr, #krate::graph::DataValue::None) };
                                match taken {
                                    #krate::graph::DataValue::Midi(buf) => ::core::option::Option::Some(buf),
                                    _ => ::core::option::Option::None,
                                }
                            } else {
                                ::core::option::Option::None
                            }
                        } else {
                            ::core::option::Option::None
                        }
                    },
                },
                DataTypeKind::Automation => quote! {
                    #field_name: {
                        if let ::core::option::Option::Some(rel_slot) = #checked_slot_expr {
                            // SAFETY: `(#g_idx, i)` with `rel_slot < self.group_len` indexes a disjoint slot in `__group_inputs`.
                            let slot_ptr = unsafe { self.group_ptr.add(rel_slot) };
                            // SAFETY: `slot_ptr` is valid, aligned, and uniquely accessed here.
                            if unsafe { ::core::matches!(&*slot_ptr, #krate::graph::DataValue::Automation(_)) } {
                                // SAFETY: Replaces `Automation` slot in-place; mismatched variants stay in `inputs` for `return_to_pool`.
                                let mut taken = unsafe { ::core::mem::replace(&mut *slot_ptr, #krate::graph::DataValue::None) };
                                taken.sanitize_non_finite_in_batch();
                                match taken {
                                    #krate::graph::DataValue::Automation(buf) => ::core::option::Option::Some(buf),
                                    _ => ::core::option::Option::None,
                                }
                            } else {
                                ::core::option::Option::None
                            }
                        } else {
                            ::core::option::Option::None
                        }
                    },
                },
                DataTypeKind::Any => quote! {
                    #field_name: {
                        if let ::core::option::Option::Some(rel_slot) = #checked_slot_expr {
                            // SAFETY: `(#g_idx, i)` with `rel_slot < self.group_len` indexes a disjoint slot in `__group_inputs`.
                            let slot_ptr = unsafe { self.group_ptr.add(rel_slot) };
                            // SAFETY: `slot_ptr` is valid, aligned, and uniquely taken in-place.
                            let mut taken = unsafe { ::core::mem::replace(&mut *slot_ptr, #krate::graph::DataValue::None) };
                            taken.sanitize_non_finite_in_batch();
                            if ::core::matches!(taken, #krate::graph::DataValue::None) {
                                ::core::option::Option::None
                            } else {
                                ::core::option::Option::Some(taken)
                            }
                        } else {
                            ::core::option::Option::None
                        }
                    },
                },
                DataTypeKind::Asset => quote! {
                    #field_name: {
                        if let ::core::option::Option::Some(rel_slot) = #checked_slot_expr {
                            // SAFETY: `(#g_idx, i)` with `rel_slot < self.group_len` borrows an immutable slot for `'a`.
                            let slot_ref: &'a #krate::graph::DataValue = unsafe { &*self.group_ptr.add(rel_slot) };
                            slot_ref.as_asset()
                        } else {
                            ::core::option::Option::None
                        }
                    },
                },
                DataTypeKind::MemoryBuffer => quote! {
                    #field_name: {
                        if let ::core::option::Option::Some(rel_slot) = #checked_slot_expr {
                            // SAFETY: `(#g_idx, i)` with `rel_slot < self.group_len` borrows an immutable slot for `'a`.
                            let slot_ref: &'a #krate::graph::DataValue = unsafe { &*self.group_ptr.add(rel_slot) };
                            slot_ref.as_memory_buffer()
                        } else {
                            ::core::option::Option::None
                        }
                    },
                },
                DataTypeKind::Control => quote! {
                    #field_name: {
                        if let ::core::option::Option::Some(rel_slot) = #checked_slot_expr {
                            // SAFETY: `(#g_idx, i)` with `rel_slot < self.group_len` reads a disjoint slot.
                            let slot_ref = unsafe { &*self.group_ptr.add(rel_slot) };
                            slot_ref.as_control().filter(|v| v.is_finite())
                        } else {
                            ::core::option::Option::None
                        }
                    },
                },
            }
        })
        .collect();

    let field = quote! { pub #grp_field_name: #iter_name<'a>, };
    let iter_def = quote! {
        #[derive(Debug)]
        pub struct #struct_name_inputs<'a> {
            #(#iter_fields)*
            pub _marker: ::core::marker::PhantomData<&'a ()>,
        }
        pub struct #iter_name<'a> {
            group_ptr: *mut #krate::graph::DataValue,
            group_len: usize,
            current: usize,
            count: usize,
            _marker: ::core::marker::PhantomData<&'a mut [#krate::graph::DataValue]>,
        }
        impl<'a> #iter_name<'a> {
            #[inline(always)]
            pub fn new(slice: &'a mut [#krate::graph::DataValue], count: usize) -> Self {
                let group_len = slice.len();
                let group_ptr = slice.as_mut_ptr();
                Self {
                    group_ptr,
                    group_len,
                    current: 0,
                    count,
                    _marker: ::core::marker::PhantomData,
                }
            }
        }
        impl<'a> ::core::iter::Iterator for #iter_name<'a> {
            type Item = #struct_name_inputs<'a>;
            #[inline(always)]
            fn next(&mut self) -> ::core::option::Option<Self::Item> {
                if self.current >= self.count {
                    return ::core::option::Option::None;
                }
                let i = self.current;
                self.current += 1;
                ::core::option::Option::Some(#struct_name_inputs {
                    #(#field_assignments)*
                    _marker: ::core::marker::PhantomData,
                })
            }
        }
    };
    let init = quote! {
        #grp_field_name: #iter_name::new(_group_inputs, #count_expr),
    };
    (field, init, iter_def)
}
