//! Strongly-typed AST representations for `#[audio_node]` attributes.

use syn::Expr;

/// Canonical `tonband::graph::DataType` variants supported on node ports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataTypeKind {
    Audio,
    Midi,
    Control,
    Any,
    Asset,
    MemoryBuffer,
    Automation,
}

impl DataTypeKind {
    pub fn from_ident(name: &str) -> Option<Self> {
        match name {
            "Audio" => Some(Self::Audio),
            "Midi" => Some(Self::Midi),
            "Control" => Some(Self::Control),
            "Any" => Some(Self::Any),
            "Asset" => Some(Self::Asset),
            "MemoryBuffer" => Some(Self::MemoryBuffer),
            "Automation" => Some(Self::Automation),
            _ => None,
        }
    }
}

pub fn expr_to_usize(expr: &Expr) -> Option<usize> {
    if let Expr::Lit(syn::ExprLit {
        lit: syn::Lit::Int(li),
        ..
    }) = expr
    {
        li.base10_digits().bytes().try_fold(0usize, |acc, byte| {
            let digit = byte.checked_sub(b'0').filter(|&d| d < 10)?;
            acc.checked_mul(10)?.checked_add(usize::from(digit))
        })
    } else {
        None
    }
}

pub struct PortInfo {
    pub name: String,
    pub types: Vec<DataTypeKind>,
    pub required: bool,
    pub doc: String,
    pub param: Option<PortParamInfo>,
    pub count: Option<Expr>,
    pub port: bool,
}

impl PortInfo {
    pub fn has_audio(&self) -> bool {
        self.types.contains(&DataTypeKind::Audio)
    }

    pub fn has_any(&self) -> bool {
        self.types.contains(&DataTypeKind::Any)
    }
}

pub struct PortParamInfo {
    pub label: String,
    pub min: f32,
    pub max: f32,
    pub has_explicit_max: bool,
    pub default: f32,
    pub unit: String,
    pub display_feedback: bool,
    /// Discrete parameter (`integer` attribute): an index, count, or on/off switch.
    pub integer: bool,
    /// Optional discrete enum labels (`labels = [...]` attribute).
    pub enum_labels: Vec<String>,
    /// Optional strongly-typed `ParamEnum` type (`enum_type = T` attribute).
    pub enum_type: Option<syn::Type>,
}

pub struct ParameterInfo {
    pub name: String,
    pub label: String,
    pub min: f32,
    pub max: f32,
    pub has_explicit_max: bool,
    pub default: f32,
    pub unit: String,
    pub doc: String,
    pub display_feedback: bool,
    /// Discrete parameter (`integer` attribute): an index, count, or on/off switch.
    pub integer: bool,
    /// Optional discrete enum labels (`labels = [...]` attribute).
    pub enum_labels: Vec<String>,
    /// Optional strongly-typed `ParamEnum` type (`enum_type = T` attribute).
    pub enum_type: Option<syn::Type>,
}

pub struct GroupInfo {
    pub name: String,
    pub count_expr: Expr,
}

pub struct GroupPortInfo {
    pub name: String,
    pub port_type: DataTypeKind,
    pub prefix: String,
    pub doc: String,
    pub param: Option<GroupPortParamInfo>,
    pub port: bool,
}

pub struct GroupPortParamInfo {
    pub label: String,
    pub default: f32,
    pub min: f32,
    pub max: f32,
    pub field: String,
}

pub struct VisualizerInfo {
    pub decimation: u32,
}

pub struct ParameterGridInfo {
    pub field: String,
    pub rows: usize,
    pub cols: usize,
    pub prefix: String,
    pub label_template: String,
    pub min: f32,
    pub max: f32,
    pub default: f32,
}
