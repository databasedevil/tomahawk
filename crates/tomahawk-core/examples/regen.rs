//! Regenerate configs for a Tomahawk folder: `cargo run --example regen -- <root>`
use std::sync::Arc;
use tomahawk_core::engine::{Engine, NoopSink};

fn main() -> anyhow::Result<()> {
    let root = std::env::args()
        .nth(1)
        .expect("usage: regen <tomahawk root>");
    let e = Engine::open(root, Arc::new(NoopSink))?;
    println!("{}", e.regenerate()?);
    Ok(())
}
