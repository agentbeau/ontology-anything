#[path = "common/catalog.rs"]
mod catalog;

use catalog::{example, json, run};
use serde_json::{json, Value};

#[test]
fn reads_yaml_and_json_and_extracts_physical_headers() {
    let dir = tempfile::tempdir().unwrap();
    let value: Value =
        serde_yaml::from_str(include_str!("../examples/catalog/contract.yaml")).unwrap();
    let json_path = dir.path().join("contract.json");
    std::fs::write(&json_path, value.to_string()).unwrap();
    for contract in [example("contract.yaml"), json_path] {
        let path = contract.to_str().unwrap();
        let out = run(&["schema", path]);
        let schema = json(&out, 0);
        let entity = &schema["entity_types"][0];
        assert_eq!(entity["name"], "Assignment");
        assert_eq!(entity["description"], "A staffing assignment.");
        assert_eq!(entity["keys"], json!(["assignment_id", "person"]));
        assert_eq!(entity["properties"]["person"]["required"], true);
        assert_eq!(
            entity["properties"]["person"]["aliases"],
            json!(["Full Name", "Worker"])
        );
        assert_eq!(schema["constraints"][0]["kind"], "unique");
        assert_eq!(
            schema["constraints"][0]["target"],
            "Assignment.assignment_id"
        );
        assert!(String::from_utf8_lossy(&out.stderr).contains("quality"));

        let out = run(&[
            "extract",
            example("assignments.csv").to_str().unwrap(),
            "--schema",
            path,
            "--offline",
            "--mode",
            "strict",
        ]);
        let graph = json(&out, 0);
        assert!(
            graph["entities"].as_array().unwrap().iter().any(|e| {
                e["type"] == "Assignment"
                    && e["properties"]["assignment_id"] == 42
                    && e["properties"]["person"] == "Naru Sol"
            }),
            "{graph}"
        );
        assert!(graph["meta"]["warnings"].to_string().contains("quality"));
    }
}

#[test]
fn inline_options_share_the_loader_and_warnings() {
    use ontology_engine::schema::ExtractionOptions;

    let raw = include_str!("../examples/catalog/contract.yaml");
    let object: Value = serde_yaml::from_str(raw).unwrap();
    for schema in [json!(raw), object] {
        let options =
            ExtractionOptions::parse(&json!({"ontology_schema":schema}).to_string()).unwrap();
        let schema = options.ontology_schema.unwrap();
        assert_eq!(schema.entity_types[0].keys, ["assignment_id", "person"]);
        assert!(options
            .schema_warnings
            .iter()
            .any(|w| w.contains("quality")));
    }
}

#[test]
fn duplicate_key_positions_fail_and_qualified_logical_names_keep_unique_rules() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("contract.yaml");
    let raw = include_str!("../examples/catalog/contract.yaml");
    std::fs::write(
        &path,
        raw.replace("primaryKeyPosition: 2", "primaryKeyPosition: 1"),
    )
    .unwrap();
    let out = run(&["schema", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("duplicate primaryKeyPosition"));

    std::fs::write(
        &path,
        raw.replace("name: Assignment", "name: Staff.Assignment"),
    )
    .unwrap();
    let out = json(&run(&["schema", path.to_str().unwrap()]), 0);
    assert_eq!(
        out["constraints"][0]["target"],
        "Staff.Assignment.assignment_id"
    );
    assert_eq!(out["constraints"][0]["params"]["property"], "assignment_id");
}
