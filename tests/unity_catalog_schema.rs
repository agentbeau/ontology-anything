#[path = "common/catalog.rs"]
mod catalog;

use catalog::{example, json, run};
use serde_json::{json, Value};

#[test]
fn reads_table_and_list_without_leaking_catalog_metadata() {
    let mut list: Value =
        serde_json::from_str(include_str!("../examples/catalog/tables.json")).unwrap();
    list["tables"][0]["storage_location"] = json!("private-location");
    list["tables"][0]["properties"] = json!({"token": "private-token"});
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.json");
    let file = path.to_str().unwrap();
    std::fs::write(&path, list["tables"][0].to_string()).unwrap();
    let single = run(&["schema", file]);
    let schema = json(&single, 0);
    let table = &schema["entity_types"][0];
    assert_eq!(table["name"], "main.staff.assignments");
    assert_eq!(table["keys"], json!(["Assignment ID", "Full Name"]));
    assert_eq!(table["properties"]["Assignment ID"]["type"], "integer");
    assert_eq!(table["properties"]["Notes"]["required"], false);
    assert_eq!(
        table["properties"]["Full Name"]["description"],
        "Name on the roster."
    );

    list["tables"].as_array_mut().unwrap().push(json!({
        "full_name":"archive.staff.assignments",
        "columns":[{"name":"id","type_name":"GEOGRAPHY"}],
        "table_constraints":[{"foreign_key_constraint":{"name":"fk"}}]
    }));
    list["tables"]
        .as_array_mut()
        .unwrap()
        .push(json!({"full_name":"main.staff.no_columns"}));
    list["next_page_token"] = json!("private-page");
    std::fs::write(&path, list.to_string()).unwrap();
    let out = run(&["schema", file]);
    let schema = json(&out, 0);
    let tables = schema["entity_types"].as_array().unwrap();
    assert_eq!(tables.len(), 3);
    assert_eq!(tables[1]["name"], "archive.staff.assignments");
    assert!(tables[1]["keys"].as_array().is_none_or(Vec::is_empty));
    let stderr = String::from_utf8_lossy(&out.stderr);
    for diagnostic in [
        "nullable",
        "unsupported type",
        "foreign_key_constraint",
        "columns",
        "next page",
    ] {
        assert!(stderr.contains(diagnostic), "{stderr}");
    }
    let combined = format!("{stderr}{schema}");
    assert!(!combined.contains("private-"));
    json(
        &run(&["schema", example("tables.json").to_str().unwrap()]),
        0,
    );
}

#[test]
fn ordinary_objects_and_colliding_catalog_names_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("input.json");
    for doc in [
        json!({"tables":[{"name":"ordinary","columns":[]}]}),
        json!({"tables":[{"full_name":"a.b.c"},{"full_name":"a.b.c"}]}),
    ] {
        std::fs::write(&path, doc.to_string()).unwrap();
        assert!(!run(&["schema", path.to_str().unwrap()]).status.success());
    }
}

#[test]
fn extracts_from_catalog_columns_using_the_qualified_entity_type() {
    let graph = json(
        &run(&[
            "extract",
            example("assignments.csv").to_str().unwrap(),
            "--schema",
            example("tables.json").to_str().unwrap(),
            "--offline",
            "--mode",
            "strict",
        ]),
        0,
    );
    let row = graph["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["properties"]["Assignment ID"] == 42)
        .unwrap();
    assert_eq!(row["type"], "main.staff.assignments");
    assert_eq!(row["properties"]["Full Name"], "Naru Sol");
    assert_eq!(row["provenance"][0]["evidence"], "42,Naru Sol,true");
}

#[test]
fn inline_catalog_keeps_warnings_and_discards_untrusted_envelope_metadata() {
    use ontology_engine::schema::ExtractionOptions;

    let catalog = json!({
        "tables": [{"full_name": "main.staff.assignments"}],
        "next_page_token": "private-token",
        "derived_from": {"tool": "private-tool"}
    });
    let options =
        ExtractionOptions::parse(&json!({"ontology_schema": catalog}).to_string()).unwrap();
    assert!(options.schema_derived_from.is_none());
    let warnings = options.schema_warnings.join("\n");
    assert!(warnings.contains("columns omitted"));
    assert!(warnings.contains("next page"));
    assert!(!warnings.contains("private-"));
}
