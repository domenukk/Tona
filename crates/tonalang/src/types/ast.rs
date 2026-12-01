//! Abstract Syntax Tree (AST) node definitions for `Tona`.

use super::{
    Box, CompactIdent, Deserialize, HashMap, Serialize, SourceLocation, String, Vec, format,
};

/// A single item imported via selective `use { name [as alias], ... } from Module`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UseItem {
    /// Original item name in the source module.
    pub name: String,
    /// Optional local alias bound in current scope (`as alias`).
    pub alias: Option<String>,
    /// Source location of the item identifier.
    pub loc: SourceLocation,
}

/// The top-level AST node representing a complete `Tona` program.
///
/// Contains an ordered list of statements that define the musical composition:
/// global settings, instrument declarations, signal routing, and arrangement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Program {
    /// Ordered list of top-level statements in the program.
    pub body: Vec<Statement>,
}

/// A discovered test case in a `Tona` program.
#[derive(Debug, Clone, PartialEq)]
pub struct DiscoveredTestCase<'a> {
    /// Fully-qualified test name (e.g. `"SoundDesign::telephone_cutoff"` or `"global_tempo"`).
    pub full_name: String,
    /// Direct test name specified in the `test` header.
    pub name: &'a str,
    /// Statements comprising the test case body.
    pub body: &'a [Statement],
    /// Source location where the test is defined.
    pub loc: &'a SourceLocation,
}

impl Program {
    /// Recursively discovers and returns all test blocks defined in this program,
    /// including those nested inside modules.
    #[must_use]
    pub fn discover_tests(&self) -> Vec<DiscoveredTestCase<'_>> {
        let mut tests = Vec::new();
        Self::collect_tests_from_slice(&self.body, "", &mut tests);
        tests
    }

    fn collect_tests_from_slice<'a>(
        stmts: &'a [Statement],
        prefix: &str,
        out: &mut Vec<DiscoveredTestCase<'a>>,
    ) {
        for stmt in stmts {
            match stmt {
                Statement::TestBlock { name, body, loc } => {
                    let full_name = if prefix.is_empty() {
                        name.clone()
                    } else {
                        format!("{prefix}::{name}")
                    };
                    out.push(DiscoveredTestCase {
                        full_name: full_name.clone(),
                        name,
                        body,
                        loc,
                    });
                    Self::collect_tests_from_slice(body, &full_name, out);
                }
                Statement::ModuleDef { name, body, .. } => {
                    let mod_prefix = if prefix.is_empty() {
                        name.clone()
                    } else {
                        format!("{prefix}::{name}")
                    };
                    Self::collect_tests_from_slice(body, &mod_prefix, out);
                }
                _ => {}
            }
        }
    }
}

/// AST node representing a single `Tona` statement.
///
/// Each variant corresponds to a distinct language construct: settings, declarations,
/// routing, loops, function definitions, and expression statements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Statement {
    /// Global configuration (e.g., `bpm: 128`, `root: "C3"`, `scale: #minor`).
    GlobalSetting {
        setting: String,
        value: Expression,
        loc: SourceLocation,
    },
    /// Variable, instrument, or effect declaration (e.g., `let kick = DrumMachine {}`).
    Declaration {
        kind: String,
        name: String,
        module_type: Option<String>,
        init: Option<Expression>,
        config: Option<HashMap<String, Expression>>,
        loc: SourceLocation,
    },
    /// Named function definition (e.g., `fn pattern(x) { ... }`).
    FunctionDef {
        name: String,
        params: Vec<String>,
        body: Vec<Self>,
        loc: SourceLocation,
    },
    /// Assignment to a variable or member (e.g., `x = 42`).
    Assignment {
        target: Expression,
        value: Expression,
        loc: SourceLocation,
    },
    /// Signal routing chain (e.g., `kick > compressor > master`).
    PipeStatement {
        source: Expression,
        operator: String,
        destination: Expression,
        chain: Vec<PipeHop>,
        loc: SourceLocation,
    },
    /// Looping block with a duration (e.g., `loop 4.bars { ... }`).
    LoopStatement {
        duration: Expression,
        body: Vec<Self>,
        loc: SourceLocation,
    },
    /// Synthesizer definition with parameters and body.
    SynthDef {
        name: String,
        params: Vec<(String, Option<Expression>)>,
        body: Vec<Self>,
        loc: SourceLocation,
    },
    /// Preset definition (SPEC §0.7): a named, reusable instrument chain or FX-only chain
    /// fragment. `preset Rhodes = Saw(...) > chorus > reverb` (instrument) or
    /// `preset telephone = > hpf > lpf > drive` (FX fragment).
    PresetDef {
        name: String,
        params: Vec<(String, Option<Expression>)>,
        body: PresetBody,
        loc: SourceLocation,
    },
    /// Legacy macro definition (SPEC §0.7, deprecated per SPEC §11 & §17).
    LegacyMacroDef {
        name: String,
        body: MacroBody,
        loc: SourceLocation,
    },
    /// Authoritative performance macro knob definition (`SPEC.md` §11, `ML.14`).
    MacroDef(crate::ast::MacroDef),
    /// Bare expression used as a statement (e.g., method call).
    ExpressionStatement {
        expression: Expression,
        loc: SourceLocation,
    },
    /// Return statement optionally carrying a value.
    Return {
        value: Option<Expression>,
        loc: SourceLocation,
    },
    /// Module definition: `module Name { ... }`.
    ModuleDef {
        /// Name of the module.
        name: String,
        /// Statements contained within the module body (presets, functions, macros, sub-modules).
        body: Vec<Self>,
        /// Source location of the `module` keyword.
        loc: SourceLocation,
    },
    /// Import directive: `use Module`, `use Module as M`, `use { a, b as c } from Module`, `use "file.tona" as F`.
    Use {
        /// Import source expression: `Expression::Identifier`, `Expression::StringLiteral` (path/URL),
        /// or `Expression::SymbolTag` (`#lofi`).
        source: Expression,
        /// Optional selective import items (`use { a, b } from Module`).
        items: Option<Vec<UseItem>>,
        /// Optional namespace alias (`use Module as M` or `use "file.tona" as M`).
        alias: Option<String>,
        /// Source location of the `use` keyword.
        loc: SourceLocation,
    },
    /// Sample pack registration directive: `use sample_pack "name", from: "url_or_path"`.
    UseSamplePack {
        /// Name of the registered sample pack (accessed via `@name/...`).
        name: String,
        /// Source URI/URL or filesystem directory path.
        source: String,
        /// Source location of the `use` keyword.
        loc: SourceLocation,
    },
    /// Enum/symbol synonym definition: `alias #canonical = #alias1 = #alias2`.
    AliasDirective {
        /// The canonical symbol tag name (e.g. "lofi" or "#lofi").
        canonical: String,
        /// The list of synonym symbol names that resolve to the canonical symbol.
        aliases: Vec<String>,
        /// Source location of the `alias` keyword.
        loc: SourceLocation,
    },
    /// In-language test block for unit and audio assertions: `test "name" { ... }`.
    TestBlock {
        /// Name or description of the test case.
        name: String,
        /// Statements contained within the test body (declarations, expressions, assertions).
        body: Vec<Self>,
        /// Source location of the `test` keyword.
        loc: SourceLocation,
    },
    /// Authoritative `song { }` timeline arrangement block (`SPEC.md` §13).
    Song(crate::ast::SongBlock),
    /// Authoritative `mix { }` mixer block (`SPEC.md` §10).
    Mix(crate::ast::MixBlock),
    /// Authoritative `live { }` live performance block (`SPEC.md` §16).
    Live(crate::ast::LiveBlock),
    /// Chord timeline `harmony [...]` statement (`SPEC.md` §7).
    Harmony {
        pattern: Expression,
        loc: SourceLocation,
    },
}

/// A single hop in a signal routing chain (e.g., `> reverb` in `kick > reverb > master`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PipeHop {
    /// Source expression on the left side of this hop.
    pub source: Expression,
    /// Routing operator (e.g., `">"`, `"<"`, `"<+>"`).
    pub operator: String,
    /// Destination expression on the right side of this hop.
    pub destination: Expression,
}

/// The body of a `preset` definition (SPEC §0.7).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum PresetBody {
    /// An instrument chain, e.g. `Saw(voices: 8) > chorus(0.6.hz) > reverb(0.25)`. Stored as a
    /// single expression and instantiated by reusing the synth-definition machinery.
    Instrument(Expression),
    /// An FX-only chain fragment, e.g. `> hpf(400.hz) > lpf(3.2.khz) > drive(0.2)`. Stored as an
    /// ordered list of FX method applications that are replayed on the receiver at use site
    /// (`lead.telephone()`).
    Fragment(Vec<FxStep>),
}

/// A single FX method application inside an FX-fragment preset (SPEC §17), e.g. `.hpf(400.hz)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FxStep {
    /// The FX method name (e.g. `"hpf"`, `"lpf"`, `"drive"`).
    pub method: String,
    /// Positional arguments passed to the FX method.
    pub args: Vec<Expression>,
    /// Named arguments (`key: value`) passed to the FX method.
    #[serde(default)]
    pub named_args: HashMap<String, Expression>,
}

/// The body of a `macro` definition (SPEC §0.7).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum MacroBody {
    /// A single expression expanded (re-evaluated) at each use site — scalar macros
    /// (`macro bright = 0.65`) and transform macros (`macro fill4 = every(4.bars, roll(16))`).
    Transform(Expression),
    /// A block of statements textually expanded at the use site. Used to define a reusable
    /// *kit* — a bundle of instruments + routing — entirely in `.tona` / the `stdlib/` units, so that
    /// `use #lofi` / `kit #lofi` (or a bare `lofi`) instantiates the whole kit.
    Block(Vec<Statement>),
}

/// AST node representing an expression in `Tona`.
///
/// Expressions produce values — numbers, strings, notes, function calls,
/// binary operations, arrays, and musical constructs like parameter locks
/// and probabilistic elements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Expression {
    /// Numeric literal with optional unit suffix (e.g., `440.0.hz`, `2.beats`).
    NumberLiteral {
        value: f64,
        unit: Option<String>,
        loc: SourceLocation,
    },
    /// String literal (e.g., `"minor"`, `"Eb1"`).
    StringLiteral { value: String, loc: SourceLocation },
    /// Musical note literal with computed MIDI number and frequency (e.g., `C4`, `Eb3`).
    NoteLiteral {
        note: String,
        midi: f64,
        freq: f64,
        loc: SourceLocation,
    },
    /// Roman numeral chord degree (e.g., `IV`, `vi`, `bVII`).
    RomanNumeral {
        numeral: String,
        degree: usize,
        quality: String,
        loc: SourceLocation,
    },
    /// Symbol tag reference (e.g., `:drop`, `#riser`).
    SymbolTag { tag: String, loc: SourceLocation },
    /// Variable or instrument name reference.
    Identifier {
        name: CompactIdent,
        loc: SourceLocation,
    },
    /// Dot-access member expression (e.g., `synth.cutoff`).
    MemberAccess {
        object: Box<Self>,
        property: String,
        loc: SourceLocation,
    },
    /// Array literal (e.g., `[C4, E4, G4]`, `[1, 2, 3]`).
    ArrayLiteral {
        elements: Vec<Self>,
        loc: SourceLocation,
    },
    /// Object / config literal with named properties.
    ObjectLiteral {
        properties: HashMap<String, Self>,
        loc: SourceLocation,
    },
    /// Binary operator expression (e.g., `a + b`, `x > reverb`).
    BinaryExpression {
        operator: String,
        left: Box<Self>,
        right: Box<Self>,
        loc: SourceLocation,
    },
    /// Unary prefix operator (e.g., `-x`, `!flag`).
    UnaryExpression {
        operator: String,
        argument: Box<Self>,
        loc: SourceLocation,
    },
    /// Function call with positional and optional named arguments.
    FunctionCall {
        callee: String,
        args: Vec<Self>,
        named_args: Option<HashMap<String, Self>>,
        loc: SourceLocation,
    },
    /// Method call on an object (e.g., `kick.on(1, 3)`).
    MethodCall {
        object: Box<Self>,
        method: String,
        args: Vec<Self>,
        named_args: Option<HashMap<String, Self>>,
        loc: SourceLocation,
    },
    /// Block expression containing a sequence of statements.
    Block {
        statements: Vec<Statement>,
        loc: SourceLocation,
    },
    /// Lambda / anonymous function (e.g., `|x| x * 2`).
    Lambda {
        params: Vec<String>,
        body: Box<Self>,
        loc: SourceLocation,
    },
    /// Weighted random choice expression (e.g., `choose([A, B, C])`).
    Choose {
        choices: Vec<Self>,
        weights: Option<Vec<Self>>,
        loc: SourceLocation,
    },
    /// Random value in a range (e.g., `rand(0.0, 1.0)`).
    Rand {
        min: Box<Self>,
        max: Box<Self>,
        loc: SourceLocation,
    },
    /// Probabilistic execution gate (e.g., `C4?0.5` — 50% chance).
    Probabilistic {
        expr: Box<Self>,
        probability: f64,
        loc: SourceLocation,
    },
    /// Parameter lock: attaches duration/velocity to a note or pattern.
    ParamLock {
        target: Box<Self>,
        params: HashMap<String, Self>,
        loc: SourceLocation,
    },
    /// Sample slice transform with pitch shift, reverse, and timing overrides.
    SliceTransform {
        index: usize,
        pitch_shift: Option<f64>,
        reverse: bool,
        duration: Option<f64>,
        velocity: Option<f64>,
        loc: SourceLocation,
    },
    /// Canonical arrow-sweep automation (`a -> b over N.bars curve:#exp`).
    ///
    /// Between numbers/units, `->` is a parameter *sweep* (this node). Between notes it is a
    /// pitch glide (a `BinaryExpression` with operator `->`). The target parameter is supplied
    /// by the enclosing method/property context; this node only carries the ramp shape.
    Sweep {
        /// Start value expression (e.g. `400.hz`).
        from: Box<Self>,
        /// End value expression (e.g. `4.khz`).
        to: Box<Self>,
        /// Optional ramp duration (`over`/`in N.bars`); `None` ⇒ enclosing section length.
        dur: Option<Box<Self>>,
        /// Optional curve shape (`curve:#exp` etc.).
        curve: Option<Box<Self>>,
        loc: SourceLocation,
    },
}

impl Expression {
    #[must_use]
    pub const fn location(&self) -> &SourceLocation {
        match self {
            Self::NumberLiteral { loc, .. }
            | Self::StringLiteral { loc, .. }
            | Self::NoteLiteral { loc, .. }
            | Self::RomanNumeral { loc, .. }
            | Self::SymbolTag { loc, .. }
            | Self::Identifier { loc, .. }
            | Self::MemberAccess { loc, .. }
            | Self::ArrayLiteral { loc, .. }
            | Self::ObjectLiteral { loc, .. }
            | Self::BinaryExpression { loc, .. }
            | Self::UnaryExpression { loc, .. }
            | Self::FunctionCall { loc, .. }
            | Self::MethodCall { loc, .. }
            | Self::Block { loc, .. }
            | Self::Lambda { loc, .. }
            | Self::Choose { loc, .. }
            | Self::Rand { loc, .. }
            | Self::Probabilistic { loc, .. }
            | Self::ParamLock { loc, .. }
            | Self::SliceTransform { loc, .. }
            | Self::Sweep { loc, .. } => loc,
        }
    }
}

pub use crate::ast::{MacroDef, MacroTarget};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_expression_location_returns_span() {
        let loc = SourceLocation {
            line: 7,
            column: 12,
            offset: 42,
        };
        let expr = Expression::NumberLiteral {
            value: 138.0,
            unit: Some("bpm".to_string()),
            loc: loc.clone(),
        };
        assert_eq!(expr.location(), &loc);
    }

    #[test]
    fn test_program_discover_tests_finds_nested_module_tests() {
        let loc = SourceLocation::default();
        let prog = Program {
            body: alloc::vec![Statement::ModuleDef {
                name: "SynthLab".to_string(),
                body: alloc::vec![Statement::TestBlock {
                    name: "filter_sweep".to_string(),
                    body: alloc::vec![],
                    loc: loc.clone(),
                }],
                loc,
            },],
        };
        let discovered = prog.discover_tests();
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].full_name, "SynthLab::filter_sweep");
        assert_eq!(discovered[0].name, "filter_sweep");
    }
}
