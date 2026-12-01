//! Visual shader attachment, stem auto-wiring, and AST shader environment builders.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

use super::{
    AudioConnection, Environment, Evaluator, Expression, RuntimeValue, SEVERITY_ERROR,
    video_timeline::{VideoSceneSource, VideoTrackSchedule},
};
use crate::{
    ast::{Program, Statement},
    types::CompiledGraph,
};

impl Evaluator {
    /// Auto-wires any stem inputs referenced by a visual shader attached to `target_node_id`.
    pub(super) fn wire_referenced_stems(&mut self, target_node_id: &str) {
        let stems = self
            .nodes
            .get_mut(target_node_id)
            .and_then(|node| node.params.remove("__referenced_stems"))
            .and_then(|val| match val {
                serde_json::Value::Array(arr) => Some(arr),
                _ => None,
            });
        if let Some(stems) = stems {
            for item in stems {
                if let (Some(track), Some(port)) = (item["track"].as_str(), item["port"].as_str()) {
                    let already_connected = self.connections.iter().any(|c| {
                        c.source_id == track
                            && c.target_id == target_node_id
                            && c.target_param.as_deref() == Some(port)
                    });
                    if !already_connected {
                        self.connections.push(AudioConnection {
                            source_id: track.to_string(),
                            source_port: None,
                            target_id: target_node_id.to_string(),
                            is_modulation: false,
                            target_param: Some(port.to_string()),
                            mod_amount: None,
                            mod_offset: None,
                            mod_via: None,
                        });
                    }
                }
            }
        }
    }

    pub(crate) fn is_visual_shader_arg(expr: &Expression, env: &Environment) -> bool {
        match expr {
            Expression::Lambda { .. } => true,
            Expression::Identifier { name, .. } => matches!(
                env.get(name.as_str()),
                Some(RuntimeValue::Function { .. } | RuntimeValue::Lambda { .. })
            ),
            Expression::NoteLiteral { note, .. } => matches!(
                env.get(note.as_str()),
                Some(RuntimeValue::Function { .. } | RuntimeValue::Lambda { .. })
            ),
            _ => false,
        }
    }

    pub(crate) fn compile_and_attach_video_shader(
        &mut self,
        params: &mut HashMap<String, serde_json::Value>,
        shader_expr: Option<&Expression>,
        sdf_expr: Option<&Expression>,
        env: &Environment,
        loc: &crate::types::SourceLocation,
    ) {
        let target_node_id = params
            .remove("__target_node_id")
            .and_then(|v| v.as_str().map(ToString::to_string));
        let compiled = crate::visual_shader::compile_tonalang_user_scene(
            shader_expr,
            sdf_expr,
            env,
            crate::visual_shader::TargetDialect::Vulkan,
        );
        let scene = match compiled {
            Ok(scene) => scene,
            Err(err_msg) => {
                self.diagnostics.push(crate::types::Diagnostic::new(
                    err_msg,
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                ));
                return;
            }
        };
        if let Some(ref target_id) = target_node_id {
            for (track, slot) in &scene.referenced_stems {
                let port_name = slot.port_name();
                let already_connected = self.connections.iter().any(|c| {
                    c.source_id == *track
                        && c.target_id == *target_id
                        && c.target_param.as_deref() == Some(port_name)
                });
                if !already_connected {
                    self.connections.push(AudioConnection {
                        source_id: track.clone(),
                        source_port: None,
                        target_id: target_id.clone(),
                        is_modulation: false,
                        target_param: Some(port_name.to_string()),
                        mod_amount: None,
                        mod_offset: None,
                        mod_via: None,
                    });
                }
            }
        }
        if target_node_id.is_none() && !scene.referenced_stems.is_empty() {
            #[derive(serde::Serialize)]
            struct ReferencedStemEntry<'a> {
                track: &'a str,
                port: &'a str,
            }

            let mut stems_json = Vec::with_capacity(scene.referenced_stems.len());
            for (track, slot) in &scene.referenced_stems {
                match serde_json::to_value(ReferencedStemEntry {
                    track,
                    port: slot.port_name(),
                }) {
                    Ok(val) => stems_json.push(val),
                    Err(err) => {
                        tracing::debug!(error = %err, "Failed serializing ReferencedStemEntry");
                    }
                }
            }
            params.insert(
                "__referenced_stems".to_string(),
                serde_json::Value::Array(stems_json),
            );
        }
        if let Some(hooks) = scene.hooks {
            let p2d = serde_json::json!(hooks.stages.pixel_2d);
            let s3d = serde_json::json!(hooks.stages.sdf_3d);
            params.insert(
                "custom_hooks_tmpl".to_string(),
                serde_json::json!(hooks.fragment),
            );
            params.insert("custom_has_2d".to_string(), p2d);
            params.insert("custom_has_sdf".to_string(), s3d);
        }
        params.insert(
            "custom_wgsl".to_string(),
            serde_json::json!(scene.kernel_wgsl),
        );
        let has_explicit_scene = params.keys().any(|k| {
            matches!(
                k.as_str(),
                "palette" | "scene" | "preset" | "style" | "preset_id"
            )
        });
        if !has_explicit_scene {
            let id = f64::from(tona_video::VideoPreset::CustomShader.preset_id());
            params.insert("palette".to_string(), serde_json::json!(id));
        }
    }
}

pub(super) fn build_shader_env_from_ast(ast: &Program) -> Environment {
    let mut env = Environment::new();
    for stmt in &ast.body {
        match stmt {
            Statement::FunctionDef {
                name, params, body, ..
            } => {
                let fn_env = env.clone();
                env.set(
                    name.clone(),
                    RuntimeValue::Lambda {
                        params: params.clone(),
                        body: alloc::boxed::Box::new(Expression::Block {
                            statements: body.clone(),
                            loc: crate::types::SourceLocation::default(),
                        }),
                        env: fn_env,
                    },
                );
            }
            Statement::Declaration {
                name,
                init: Some(Expression::NumberLiteral { value, .. }),
                ..
            } => {
                env.set(name.clone(), RuntimeValue::Number(*value));
            }
            Statement::Assignment {
                target: Expression::Identifier { name, .. },
                value: Expression::NumberLiteral { value, .. },
                ..
            } => {
                env.set(name.to_string(), RuntimeValue::Number(*value));
            }
            Statement::Declaration {
                name,
                init: Some(Expression::Lambda { params, body, .. }),
                ..
            } => {
                let fn_env = env.clone();
                env.set(
                    name.clone(),
                    RuntimeValue::Lambda {
                        params: params.clone(),
                        body: body.clone(),
                        env: fn_env,
                    },
                );
            }
            Statement::Assignment {
                target: Expression::Identifier { name, .. },
                value: Expression::Lambda { params, body, .. },
                ..
            } => {
                let fn_env = env.clone();
                env.set(
                    name.to_string(),
                    RuntimeValue::Lambda {
                        params: params.clone(),
                        body: body.clone(),
                        env: fn_env,
                    },
                );
            }
            _ => {}
        }
    }
    env
}

pub(super) fn compile_schedule_shaders_and_wire_stems(
    trk: &str,
    schedule: &VideoTrackSchedule,
    shader_env: &Environment,
    graph: &mut CompiledGraph,
) {
    for entry in &schedule.entries {
        if let VideoSceneSource::ShaderFunction(ref fn_name) = entry.source
            && fn_name != "custom_shader"
            && shader_env.get(fn_name).is_some()
        {
            let ident_expr = Expression::Identifier {
                name: fn_name.as_str().into(),
                loc: crate::types::SourceLocation::default(),
            };
            match crate::visual_shader::compile_tonalang_user_scene(
                Some(&ident_expr),
                None,
                shader_env,
                crate::visual_shader::TargetDialect::Vulkan,
            ) {
                Ok(scene) => {
                    if let Some(node) = graph.nodes.get_mut(trk) {
                        if let Some(hooks) = scene.hooks {
                            node.params.insert(
                                "custom_hooks_tmpl".to_string(),
                                serde_json::json!(hooks.fragment),
                            );
                            node.params.insert(
                                "custom_has_2d".to_string(),
                                serde_json::json!(hooks.stages.pixel_2d),
                            );
                            node.params.insert(
                                "custom_has_sdf".to_string(),
                                serde_json::json!(hooks.stages.sdf_3d),
                            );
                        }
                        node.params.insert(
                            "custom_wgsl".to_string(),
                            serde_json::json!(scene.kernel_wgsl),
                        );
                    }
                    for (stem_track, slot) in &scene.referenced_stems {
                        let port_name = slot.port_name();
                        let already_connected = graph.connections.iter().any(|c| {
                            c.source_id == *stem_track
                                && c.target_id == *trk
                                && c.target_param.as_deref() == Some(port_name)
                        });
                        if !already_connected {
                            graph.connections.push(crate::types::AudioConnection {
                                source_id: stem_track.clone(),
                                source_port: None,
                                target_id: trk.to_string(),
                                is_modulation: false,
                                target_param: Some(port_name.to_string()),
                                mod_amount: None,
                                mod_offset: None,
                                mod_via: None,
                            });
                        }
                    }
                }
                Err(err) => {
                    tracing::warn!(
                        track = %trk,
                        shader_fn = %fn_name,
                        error = %err,
                        "Failed to compile user visual shader scene"
                    );
                }
            }
        }
    }
}
