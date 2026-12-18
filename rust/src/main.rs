fn main() {
    eprintln!(
        "harness {}: the Rust kernel is being ported",
        harness::VERSION
    );
    std::process::exit(harness::util::EXIT_ERROR);
}
