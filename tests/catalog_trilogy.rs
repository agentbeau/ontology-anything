#[path = "common/catalog.rs"]
mod catalog;

use catalog::{example, json, run};

#[test]
fn contract_keys_and_csv_provenance_reach_both_consumers() {
    let extract = |format| {
        json(
            &run(&[
                "extract",
                example("assignments.csv").to_str().unwrap(),
                "--schema",
                example("contract.yaml").to_str().unwrap(),
                "--offline",
                "--mode",
                "strict",
                "--format",
                format,
            ]),
            0,
        )
    };
    let graph = extract("property_graph");
    assert_eq!(
        graph["schema"]["entity_types"][0]["keys"],
        serde_json::json!(["assignment_id", "person"])
    );
    let row = graph["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["properties"]["assignment_id"] == 42)
        .unwrap();
    assert_eq!(row["provenance"][0]["evidence"], "42,Naru Sol,true");
    assert_eq!(row["provenance"][0]["char_start"], 34);

    let bundle = extract("auto_ontology_mcp");
    assert_eq!(
        bundle["entities"][0]["keys"],
        serde_json::json!(["assignment_id", "person"])
    );
    let row = bundle["records"][0]["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["assignment_id"] == 42)
        .unwrap();
    assert_eq!(row["_locator"], "chars 34-36");
    assert_eq!(row["_evidence"], "42,Naru Sol,true");
}
