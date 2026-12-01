//! Diagnostic CLI binary printing `ProcessContext` audio frame layout metadata.

use tonband::graph::ProcessContext;

fn main() {
    let ctx = ProcessContext::new(48_000.0, 2, 128);
    println!(
        "ProcessContext: size={}B align={}B sample_rate={}Hz channels={} delta_time={:.6}s",
        core::mem::size_of::<ProcessContext<'_>>(),
        core::mem::align_of::<ProcessContext<'_>>(),
        ctx.sample_rate,
        ctx.channels,
        ctx.delta_time,
    );
}
