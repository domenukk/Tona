//! Shared helpers for `tonalang` integration tests.

use tonalang::types::CompiledGraph;

/// True if `source` reaches the `master` terminal THROUGH the M2 default mix/master
/// chain: `source` must reach the auto-mixer (`__automix`) by following plain
/// (non-modulation) audio edges, AND `__automix` must feed `master`.
///
/// This is deliberately *chain-faithful* rather than a loose "any path to master":
/// it returns false if the signal path is severed before the mixer, or if the
/// `__automix -> out` dry hop is missing. That means it cannot mask a broken
/// interpose (e.g. a severed inline reverb/delay send that no longer reaches the
/// mixer) — it only passes when the signal genuinely traverses the expected default
/// chain (`source -> ... -> __automix -> out`). Mirrors the F1 lib-test fix.
#[must_use]
pub fn routes_to_master_via_default_chain(graph: &CompiledGraph, source: &str) -> bool {
    // The auto-mixer must feed the master bus (the default dry path).
    let mixer_feeds_master = graph
        .connections
        .iter()
        .any(|c| !c.is_modulation && c.source_id == "__automix" && c.target_id == "out");
    if !mixer_feeds_master {
        return false;
    }

    // `source` must reach the auto-mixer by following plain (non-modulation) edges.
    let mut stack = vec![source.to_string()];
    let mut visited: Vec<String> = Vec::new();
    while let Some(cur) = stack.pop() {
        if cur == "__automix" {
            return true;
        }
        if visited.iter().any(|v| v == &cur) {
            continue;
        }
        visited.push(cur.clone());
        for c in &graph.connections {
            if !c.is_modulation && c.source_id == cur {
                stack.push(c.target_id.clone());
            }
        }
    }
    false
}
