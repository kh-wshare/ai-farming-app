//! Embeds `schema/V###__name.cql` (repository root) as `schema::MIGRATIONS`, in version order.
//! Adding a migration needs no code change: drop the file in `schema/` and rebuild.

use std::{env, fs, path::PathBuf};

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let dir = manifest.join("../../../schema");
    let dir = dir
        .canonicalize()
        .unwrap_or_else(|e| panic!("schema directory {}: {e}", dir.display()));
    println!("cargo:rerun-if-changed={}", dir.display());

    let mut found: Vec<(u32, String, PathBuf)> = Vec::new();
    for entry in fs::read_dir(&dir).expect("read schema/") {
        let path = entry.expect("schema/ entry").path();
        let file = path
            .file_name()
            .and_then(|f| f.to_str())
            .unwrap_or_default()
            .to_owned();
        if !file.starts_with('V') {
            continue;
        }
        println!("cargo:rerun-if-changed={}", path.display());
        let parsed = file.strip_suffix(".cql").and_then(|stem| {
            let (version, name) = stem[1..].split_once("__")?;
            let ok = version.len() == 3
                && version.chars().all(|c| c.is_ascii_digit())
                && !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            ok.then(|| (version.parse::<u32>().ok(), name.to_owned()))
        });
        let Some((Some(version), name)) = parsed else {
            panic!(
                "schema/{file}: migrations are named V###__lower_snake_name.cql, e.g. V002__add_alerts.cql"
            );
        };
        if version == 0 {
            panic!("schema/{file}: versions start at V001");
        }
        if let Some((_, other, _)) = found.iter().find(|(v, ..)| *v == version) {
            panic!("schema/{file}: V{version:03} is also used by {other}");
        }
        found.push((version, name, path));
    }
    found.sort_by_key(|(v, ..)| *v);
    for (i, (version, name, _)) in found.iter().enumerate() {
        let expected = i as u32 + 1;
        if *version != expected {
            panic!(
                "schema/: V{expected:03} is missing (next is V{version:03}__{name}); versions have no gaps"
            );
        }
    }

    let mut out = String::from("&[\n");
    for (version, name, path) in &found {
        out.push_str(&format!(
            "    Migration {{ version: {version}, name: {name:?}, cql: include_str!({:?}) }},\n",
            path.display().to_string()
        ));
    }
    out.push(']');
    let dest = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("migrations.rs");
    fs::write(dest, out).expect("write migrations.rs");
}
