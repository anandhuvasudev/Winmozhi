use std::{env, fs, path::PathBuf};

#[path = "src/corpus_index.rs"]
mod corpus_index;

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let corpus = manifest.join("../../assets/corpus_data.bin");
    println!("cargo:rerun-if-changed={}", corpus.display());
    println!("cargo:rerun-if-changed=src/corpus_index.rs");
    let data = fs::read(&corpus).expect("Read packed corpus_data.bin");
    let (exact, skeleton) = corpus_index::build_offsets(&data)
        .expect("Validate existing postcard corpus and build offsets");
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(output.join("corpus_exact_offsets.bin"), exact).expect("Write exact offsets");
    fs::write(output.join("corpus_skel_offsets.bin"), skeleton).expect("Write skeleton offsets");
}
