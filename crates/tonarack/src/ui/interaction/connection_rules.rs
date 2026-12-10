//! Single-source-of-truth port connection validation rules and UI rejection feedback.

use bevy::prelude::*;

use crate::audio::graph::{DataType, NodeId};

/// Port signal direction used in connection diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortDirection {
    /// Input jack receiving signal into a module.
    Input,
    /// Output jack emitting signal from a module.
    Output,
}

/// Typed explanation for why a cable connection was rejected or disconnected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionRejectionReason {
    /// Source and target refer to the exact same port jack.
    SamePort,
    /// Attempted to wire two inputs together or two outputs together.
    SameDirection {
        /// Direction shared by both ports.
        direction: PortDirection,
    },
    /// Output signal type cannot feed the input port's accepted types.
    IncompatibleTypes {
        /// Primary type of the output port.
        source_type: DataType,
        /// Primary type of the input port.
        target_type: DataType,
    },
    /// Direct self-feedback (`node -> node`) requires an `Audio` output for 1-block feedback storage.
    NonAudioSelfFeedback {
        /// Primary type of the non-audio output port.
        source_type: DataType,
    },
    /// Identical wire already exists in the graph.
    DuplicateWire,
    /// Referenced port name is absent from the module's definition.
    UnknownPort {
        /// Missing port name.
        pin: String,
    },
    /// One or both module definitions have not finished spawning yet.
    MissingNodeDefinition,
}

impl ConnectionRejectionReason {
    /// Formats a concise, user-facing explanation for HUD tooltips and status toasts.
    #[must_use]
    pub fn ui_message(&self) -> String {
        match self {
            Self::SamePort => String::from("Cannot connect a port to itself"),
            Self::SameDirection {
                direction: PortDirection::Input,
            } => String::from("Cannot connect input to input"),
            Self::SameDirection {
                direction: PortDirection::Output,
            } => String::from("Cannot connect output to output"),
            Self::IncompatibleTypes {
                source_type,
                target_type,
            } => format!("Incompatible ports: {source_type} cannot feed {target_type}"),
            Self::NonAudioSelfFeedback { source_type } => {
                format!("Self-feedback requires an Audio output (got {source_type})")
            }
            Self::DuplicateWire => String::from("Ports are already connected"),
            Self::UnknownPort { pin } => format!("Unknown port '{pin}' on module"),
            Self::MissingNodeDefinition => String::from("Module ports are still initializing"),
        }
    }
}

/// Nearest incompatible port currently hovered during an active cable drag or tap-to-connect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoveredInvalidPort {
    /// Node owning the rejected candidate port.
    pub node_id: NodeId,
    /// Pin name of the rejected candidate port.
    pub pin_id: String,
    /// Structured reason explaining why the connection is disallowed.
    pub reason: ConnectionRejectionReason,
}

/// Validates a directed `(output -> input)` connection against multi-type [`DataType`] slices.
///
/// Direct self-feedback (`src_node == dst_node`) is permitted when the output port supports
/// [`DataType::Audio`] (backed by 1-block delayed `BufferRef::Feedback` in the audio engine)
/// and the port data types are compatible.
///
/// # Errors
/// Returns the first [`ConnectionRejectionReason`] explaining why the connection is invalid.
pub fn validate_directed_port_types(
    src_node: NodeId,
    src_pin: &str,
    src_types: &[DataType],
    dst_node: NodeId,
    dst_pin: &str,
    dst_types: &[DataType],
) -> Result<(), ConnectionRejectionReason> {
    if src_node == dst_node && src_pin == dst_pin {
        return Err(ConnectionRejectionReason::SamePort);
    }
    let types_compatible = src_types
        .iter()
        .any(|st| dst_types.iter().any(|dt| st.is_compatible_with(dt)));
    let primary_src = src_types.first().copied().unwrap_or(DataType::Control);
    let primary_dst = dst_types.first().copied().unwrap_or(DataType::Control);
    if !types_compatible {
        return Err(ConnectionRejectionReason::IncompatibleTypes {
            source_type: primary_src,
            target_type: primary_dst,
        });
    }
    if src_node == dst_node && !src_types.contains(&DataType::Audio) {
        return Err(ConnectionRejectionReason::NonAudioSelfFeedback {
            source_type: primary_src,
        });
    }
    Ok(())
}

/// Endpoint descriptor passed to [`validate_port_endpoints`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortEndpointSpec<'a> {
    /// Owning node ID.
    pub node_id: NodeId,
    /// Pin name on the owning node.
    pub pin_id: &'a str,
    /// Primary signal type rendered for the port.
    pub data_type: DataType,
    /// Direction of the port (`Input` vs `Output`).
    pub direction: PortDirection,
}

/// Validates a `(source, candidate)` pair of [`PortEndpointSpec`]s.
///
/// # Errors
/// Returns the [`ConnectionRejectionReason`] explaining why the connection is disallowed.
pub fn validate_port_endpoints(
    source: PortEndpointSpec<'_>,
    candidate: PortEndpointSpec<'_>,
) -> Result<(), ConnectionRejectionReason> {
    let same_pin = source.pin_id == candidate.pin_id;
    if source.node_id == candidate.node_id && same_pin {
        return Err(ConnectionRejectionReason::SamePort);
    }
    if source.direction == candidate.direction {
        return Err(ConnectionRejectionReason::SameDirection {
            direction: source.direction,
        });
    }
    let (out_type, in_type) = match source.direction {
        PortDirection::Input => (candidate.data_type, source.data_type),
        PortDirection::Output => (source.data_type, candidate.data_type),
    };
    if !out_type.is_compatible_with(&in_type) {
        return Err(ConnectionRejectionReason::IncompatibleTypes {
            source_type: out_type,
            target_type: in_type,
        });
    }
    if source.node_id == candidate.node_id && !matches!(out_type, DataType::Audio) {
        return Err(ConnectionRejectionReason::NonAudioSelfFeedback {
            source_type: out_type,
        });
    }
    Ok(())
}

/// Queues a transient top-bar status toast message without introducing extra `ResMut` borrows.
#[cfg(feature = "std")]
pub fn post_connection_status_toast(commands: &mut Commands, message: String) {
    commands.queue(move |world: &mut World| {
        let now = world
            .get_resource::<Time>()
            .map_or(0.0, Time::elapsed_secs_f64);
        if let Some(mut toast) =
            world.get_resource_mut::<crate::audio::persistence::PersistenceStatusToast>()
        {
            toast.set_warning(message, now);
        }
    });
}

/// No-op toast sink on `no_std` builds without `PersistenceStatusToast`.
#[cfg(not(feature = "std"))]
pub fn post_connection_status_toast(_: &mut Commands, _: String) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directed_validation_allows_audio_self_feedback_and_rejects_non_audio_self_loops() {
        let osc = NodeId::new();
        let other = NodeId::new();

        assert_eq!(
            validate_directed_port_types(
                osc,
                "out",
                &[DataType::Audio],
                osc,
                "fm",
                &[DataType::Audio, DataType::Control],
            ),
            Ok(())
        );
        assert_eq!(
            validate_directed_port_types(
                osc,
                "out",
                &[DataType::Audio],
                osc,
                "freq",
                &[DataType::Control],
            ),
            Ok(())
        );
        assert_eq!(
            validate_directed_port_types(
                osc,
                "out",
                &[DataType::Audio],
                osc,
                "out",
                &[DataType::Audio],
            ),
            Err(ConnectionRejectionReason::SamePort)
        );
        assert_eq!(
            validate_directed_port_types(
                osc,
                "out",
                &[DataType::Control],
                osc,
                "in",
                &[DataType::Control],
            ),
            Err(ConnectionRejectionReason::NonAudioSelfFeedback {
                source_type: DataType::Control,
            })
        );
        assert_eq!(
            validate_directed_port_types(
                osc,
                "out",
                &[DataType::Audio],
                other,
                "midi",
                &[DataType::Midi],
            ),
            Err(ConnectionRejectionReason::IncompatibleTypes {
                source_type: DataType::Audio,
                target_type: DataType::Midi,
            })
        );
    }

    #[test]
    fn endpoint_validation_distinguishes_same_direction_and_messages_are_user_readable() {
        let a = NodeId::new();
        let b = NodeId::new();

        let err_out = validate_port_endpoints(
            PortEndpointSpec {
                node_id: a,
                pin_id: "out",
                data_type: DataType::Audio,
                direction: PortDirection::Output,
            },
            PortEndpointSpec {
                node_id: b,
                pin_id: "out",
                data_type: DataType::Audio,
                direction: PortDirection::Output,
            },
        )
        .expect_err("output -> output must fail");
        assert_eq!(
            err_out,
            ConnectionRejectionReason::SameDirection {
                direction: PortDirection::Output,
            }
        );
        assert_eq!(err_out.ui_message(), "Cannot connect output to output");

        let err_in = validate_port_endpoints(
            PortEndpointSpec {
                node_id: a,
                pin_id: "freq",
                data_type: DataType::Audio,
                direction: PortDirection::Input,
            },
            PortEndpointSpec {
                node_id: b,
                pin_id: "fm",
                data_type: DataType::Audio,
                direction: PortDirection::Input,
            },
        )
        .expect_err("input -> input must fail");
        assert_eq!(err_in.ui_message(), "Cannot connect input to input");
    }

    #[cfg(feature = "std")]
    #[test]
    fn post_connection_status_toast_writes_message_to_resource() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<crate::audio::persistence::PersistenceStatusToast>()
            .add_systems(Update, |mut commands: Commands| {
                post_connection_status_toast(
                    &mut commands,
                    ConnectionRejectionReason::DuplicateWire.ui_message(),
                );
            });
        app.update();
        let toast = app
            .world()
            .resource::<crate::audio::persistence::PersistenceStatusToast>();
        let (msg, _) = toast.active.as_ref().expect("toast should be populated");
        assert_eq!(msg, "Ports are already connected");
        assert_eq!(
            toast.severity,
            crate::audio::persistence::StatusToastSeverity::Warning
        );
    }
}
