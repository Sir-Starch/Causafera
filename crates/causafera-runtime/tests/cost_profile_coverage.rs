//! Every production digest site must report to the diagnostic hash counters.
use std::{fs, path::Path};

fn visit(directory: &Path, unattributed: &mut Vec<String>) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name != "tests") {
                visit(&path, unattributed);
            }
            continue;
        }
        if path.extension().is_none_or(|extension| extension != "rs")
            // Declared `#[cfg(test)]` by their parent module.
            || path
                .file_name()
                .is_some_and(|name| name == "tests.rs" || name == "digest_inventory.rs")
        {
            continue;
        }
        let source = fs::read_to_string(&path).unwrap();
        // Inline test modules trail their file and are not production code.
        let production = source
            .split("#[cfg(test)]\nmod tests")
            .next()
            .unwrap_or_default();
        let sites = production.matches("blake3::hash(").count()
            + production.matches("Hasher::new()").count()
            + production.matches("Hasher::new_derive_key(").count()
            + production.matches("Hasher::new_keyed(").count();
        let counted = production.matches("cost_profile::hashed(").count();
        if counted < sites {
            unattributed.push(format!("{}: {counted} of {sites}", path.display()));
        }
    }
}

#[test]
fn every_production_digest_site_is_counted() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut unattributed = Vec::new();
    for entry in fs::read_dir(crates).unwrap() {
        let source = entry.unwrap().path().join("src");
        if source.is_dir() {
            visit(&source, &mut unattributed);
        }
    }
    unattributed.sort();
    assert!(
        unattributed.is_empty(),
        "uncounted digests: {unattributed:#?}"
    );
}
