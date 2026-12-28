#[path = "common/catalog.rs"]
mod catalog;

use catalog::{example, json, run};
use serde_json::{json, Value};

#[test]
fn reports_structural_violations_and_incomplete_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tables.json");
    let compare = || {
        run(&[
            "schema",
            example("contract.yaml").to_str().unwrap(),
            "--compare-catalog",
            path.to_str().unwrap(),
        ])
    };
    let seed: Value =
        serde_json::from_str(include_str!("../examples/catalog/tables.json")).unwrap();
    std::fs::write(&path, seed.to_string()).unwrap();
    let out = json(&compare(), 0);
    assert_eq!(out["status"], "match");
    assert_eq!(out["findings"], json!([]));

    let mut catalog = seed.clone();
    let columns = catalog["tables"][0]["columns"].as_array_mut().unwrap();
    columns.remove(0);
    columns[0]["type_name"] = json!("STRING");
    columns[1]["nullable"] = json!(true);
    // Keep the catalog metadata internally consistent after removing a column.
    catalog["tables"][0]
        .as_object_mut()
        .unwrap()
        .remove("table_constraints");
    std::fs::write(&path, catalog.to_string()).unwrap();
    let out = json(&compare(), 1);
    assert_eq!(out["status"], "violation");
    assert_eq!(
        out["findings"],
        json!([
            {"status":"violation","location":{"table":"main.staff.assignments","column":"Full Name"},"expected":"present","observed":"missing","reason":"missing_column"},
            {"status":"violation","location":{"table":"main.staff.assignments","column":"Assignment ID"},"expected":"integer","observed":"string","reason":"incompatible_type"},
            {"status":"violation","location":{"table":"main.staff.assignments","column":"Is Active"},"expected":false,"observed":true,"reason":"nullable_required_column"}
        ])
    );

    std::fs::write(&path, r#"{"tables":[]}"#).unwrap();
    let out = json(&compare(), 1);
    assert_eq!(out["findings"][0]["reason"], "missing_table");

    std::fs::write(&path, r#"{"tables":[],"next_page_token":"private-page"}"#).unwrap();
    let out = json(&compare(), 2);
    assert_eq!(out["status"], "unknown");
    assert!(out["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["reason"] == "incomplete_catalog"));
    assert!(!out.to_string().contains("private-page"));

    let mut catalog = seed;
    catalog["tables"][0]
        .as_object_mut()
        .unwrap()
        .remove("columns");
    std::fs::write(&path, catalog.to_string()).unwrap();
    let out = json(&compare(), 2);
    assert_eq!(out["findings"][0]["reason"], "columns_omitted");
}

#[test]
fn short_table_name_requires_a_unique_match() {
    let dir = tempfile::tempdir().unwrap();
    let contract = dir.path().join("contract.yaml");
    std::fs::write(
        &contract,
        include_str!("../examples/catalog/contract.yaml")
            .replace("main.staff.assignments", "assignments"),
    )
    .unwrap();
    let path = dir.path().join("tables.json");
    let mut catalog: Value =
        serde_json::from_str(include_str!("../examples/catalog/tables.json")).unwrap();
    catalog["tables"]
        .as_array_mut()
        .unwrap()
        .push(json!({"full_name":"archive.staff.assignments"}));
    std::fs::write(&path, catalog.to_string()).unwrap();
    let out = json(
        &run(&[
            "schema",
            contract.to_str().unwrap(),
            "--compare-catalog",
            path.to_str().unwrap(),
        ]),
        2,
    );
    assert_eq!(out["findings"][0]["reason"], "ambiguous_table");
    assert_eq!(
        out["findings"][0]["observed"],
        json!(["archive.staff.assignments", "main.staff.assignments"])
    );
}

#[test]
fn distinguishes_unknown_column_metadata_from_incompatible_scalar_types() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tables.json");
    let mut snapshot: Value =
        serde_json::from_str(include_str!("../examples/catalog/tables.json")).unwrap();
    snapshot["tables"][0]["columns"][0]["type_name"] = json!("STRUCT");
    snapshot["tables"][0]["columns"][1]
        .as_object_mut()
        .unwrap()
        .remove("nullable");
    std::fs::write(&path, snapshot.to_string()).unwrap();
    let out = json(
        &run(&[
            "schema",
            example("contract.yaml").to_str().unwrap(),
            "--compare-catalog",
            path.to_str().unwrap(),
        ]),
        2,
    );
    assert_eq!(
        out["findings"],
        json!([
            {"status":"unknown","location":{"table":"main.staff.assignments","column":"Full Name"},"expected":"string","observed":null,"reason":"unknown_catalog_type"},
            {"status":"unknown","location":{"table":"main.staff.assignments","column":"Assignment ID"},"expected":false,"observed":null,"reason":"unknown_nullability"}
        ])
    );
}

#[test]
fn an_integer_catalog_column_fits_a_number_contract() {
    let dir = tempfile::tempdir().unwrap();
    let contract = dir.path().join("contract.yaml");
    std::fs::write(
        &contract,
        include_str!("../examples/catalog/contract.yaml")
            .replace("logicalType: integer", "logicalType: number"),
    )
    .unwrap();
    let out = json(
        &run(&[
            "schema",
            contract.to_str().unwrap(),
            "--compare-catalog",
            example("tables.json").to_str().unwrap(),
        ]),
        0,
    );
    assert_eq!(out["status"], "match");
}
