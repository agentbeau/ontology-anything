//! Check the shipping CLI, package metadata and GitHub release body.

use serde_yaml::Value;
use std::fs;
use std::path::Path;
use std::process::Command;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn read(path: &str) -> String {
    fs::read_to_string(root().join(path)).unwrap_or_else(|err| panic!("read {path}: {err}"))
}

#[test]
fn cli_workspace_and_plugin_versions_agree() {
    let version = env!("CARGO_PKG_VERSION");
    let output = Command::new(env!("CARGO_BIN_EXE_ontology-anything"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        format!("ontology-anything {version}")
    );

    let lock: toml::Value = toml::from_str(&read("Cargo.lock")).unwrap();
    let local_packages: Vec<_> = lock["package"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|package| package.get("source").is_none())
        .collect();
    for name in ["ontology-anything", "oa-convert", "oa-charset", "oa-names"] {
        let package = local_packages
            .iter()
            .find(|package| package["name"].as_str() == Some(name))
            .unwrap_or_else(|| panic!("{name} missing from Cargo.lock"));
        assert_eq!(package["version"].as_str(), Some(version), "{name}");
    }

    let plugin: serde_json::Value =
        serde_json::from_str(&read(".claude-plugin/plugin.json")).unwrap();
    assert_eq!(plugin["version"].as_str(), Some(version));
}

fn release_notes(changelog: &str, version: &str) -> String {
    let workflow: Value = serde_yaml::from_str(&read(".github/workflows/release.yml")).unwrap();
    let steps = workflow["jobs"]["publish"]["steps"].as_sequence().unwrap();
    let extract = steps
        .iter()
        .find(|step| step["name"].as_str() == Some("Extract release notes"))
        .expect("release notes extraction step")["run"]
        .as_str()
        .unwrap();
    let release = steps
        .iter()
        .find(|step| step["with"]["body_path"].as_str() == Some("release_notes.md"))
        .expect("publication uses the extracted release notes");
    assert_eq!(
        release["with"]["generate_release_notes"].as_bool(),
        Some(false)
    );

    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("CHANGELOG.md"), changelog).unwrap();
    let output = Command::new("bash")
        .args(["-e", "-c", extract])
        .env("GITHUB_REF_NAME", format!("v{version}"))
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    fs::read_to_string(dir.path().join("release_notes.md")).unwrap()
}

#[test]
fn github_release_notes_are_short_and_exclude_other_versions() {
    let version = env!("CARGO_PKG_VERSION");
    let changelog = read("CHANGELOG.md");
    let notes = release_notes(&changelog, version);
    assert!(!notes.trim().is_empty(), "release notes for {version}");
    assert!(
        notes.len() < 8_000,
        "release notes for {version} exceed 8 KB"
    );

    let other_versions = "## [Unreleased]\n\nUnreleased changes.\n\n\
                          ## [999.0.0] - 2099-01-01\n\nNotes for a later release.\n\n";
    let with_newer_notes = changelog.replacen("## [Unreleased]\n", other_versions, 1);
    assert_eq!(release_notes(&with_newer_notes, version), notes);

    let fixture = format!(
        "## [Unreleased]\n\nUpcoming.\n\n## [{version}] - 2026-01-01\n\n\
         Published summary.\n\n[Details](https://example.com/details)\n\n\
         ## [0.0.0] - 2025-01-01\n\nOlder notes.\n"
    );
    assert_eq!(
        release_notes(&fixture, version),
        "Published summary.\n\n[Details](https://example.com/details)\n"
    );
}

#[test]
fn catalog_release_summary_links_to_its_full_changelog() {
    let changelog = read("CHANGELOG.md");
    let (version, _) = changelog
        .rsplit("\n## [")
        .filter_map(|section| section.split_once("] - "))
        .find(|(_, body)| body.contains("ODCS") && body.contains("Unity Catalog"))
        .expect("released catalog support");
    let notes = release_notes(&changelog, version);
    assert!(notes.contains("ODCS") && notes.contains("Unity Catalog"));

    let archive = format!("docs/releases/{version}.md");
    let repository = env!("CARGO_PKG_REPOSITORY");
    assert!(notes.contains(&format!(
        "[Full changelog]({repository}/blob/v{version}/{archive})"
    )));
    assert!(read(&archive).contains("Integers past 2^53 keep every digit"));
}
