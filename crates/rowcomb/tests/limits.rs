//! The limits from docs/architecture.md. They need an optimised program:
//! `cargo test --release -p rowcomb --test limits -- --ignored`

#[test]
#[ignore = "needs an optimised program"]
fn the_program_stays_small() {
    const MOST: f64 = 30.0;
    if cfg!(debug_assertions) {
        panic!("run this with --release, or it measures the wrong program");
    }
    let size = std::fs::metadata(env!("CARGO_BIN_EXE_rowcomb")).unwrap().len() as f64 / 1_000_000.0;
    println!("The program takes {size:.1} MB of at most {MOST} MB");
    assert!(size <= MOST, "{size:.1} MB is more than the {MOST} MB we promise");
}
