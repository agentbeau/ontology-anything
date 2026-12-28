use super::{
    odcs::{odcs_document, parse_odcs},
    unity::{parse_unity, unity_document},
    Table,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum FindingStatus {
    Violation,
    Unknown,
}

use FindingStatus::{Unknown, Violation};

#[derive(serde::Serialize)]
struct Location<'a> {
    table: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    column: Option<&'a str>,
}

#[derive(serde::Serialize)]
struct Finding<'a> {
    status: FindingStatus,
    location: Location<'a>,
    expected: Value,
    observed: Value,
    reason: &'static str,
}

impl<'a> Location<'a> {
    fn finding(
        &self,
        status: FindingStatus,
        reason: &'static str,
        expected: impl Into<Value>,
        observed: impl Into<Value>,
    ) -> Finding<'a> {
        Finding {
            status,
            location: Self {
                table: self.table,
                column: self.column,
            },
            expected: expected.into(),
            observed: observed.into(),
            reason,
        }
    }
}

fn compare_columns<'a>(
    expected: &'a Table<'_>,
    observed: &Table<'_>,
    findings: &mut Vec<Finding<'a>>,
) {
    let location = Location {
        table: Some(&expected.physical),
        column: None,
    };
    let Some(columns) = &observed.columns else {
        findings.push(location.finding(Unknown, "columns_omitted", "column metadata", Value::Null));
        return;
    };
    let columns: BTreeMap<_, _> = columns
        .iter()
        .map(|c| (c.name.to_ascii_lowercase(), c))
        .collect();
    for column in expected.columns.iter().flatten() {
        let at = Location {
            column: Some(column.physical),
            ..location
        };
        let Some(actual) = columns.get(&column.physical.to_ascii_lowercase()) else {
            findings.push(at.finding(Violation, "missing_column", "present", "missing"));
            continue;
        };
        match (column.scalar, actual.scalar) {
            (Some(want), Some(got)) if want != got && (want, got) != ("number", "integer") => {
                findings.push(at.finding(Violation, "incompatible_type", want, got));
            }
            (None, got) => findings.push(at.finding(
                Unknown,
                "unknown_contract_type",
                "supported scalar",
                json!(got),
            )),
            (Some(want), None) => {
                findings.push(at.finding(Unknown, "unknown_catalog_type", want, Value::Null))
            }
            _ => {}
        }
        if column.nullable == Some(false) {
            match actual.nullable {
                Some(false) => {}
                Some(true) => {
                    findings.push(at.finding(Violation, "nullable_required_column", false, true))
                }
                None => {
                    findings.push(at.finding(Unknown, "unknown_nullability", false, Value::Null))
                }
            }
        }
    }
}

/// Compare only the supplied contract and catalog snapshot. Return the JSON report and
/// the process exit code (0 match, 1 known violation, 2 otherwise indeterminate).
pub fn compare(contract: &str, catalog: &str) -> Result<(Value, u8), String> {
    let contract = odcs_document(contract)?;
    let catalog = unity_document(catalog)?;
    let contract = parse_odcs(&contract)?;
    let catalog = parse_unity(&catalog)?;
    let mut qualified = BTreeMap::new();
    let mut short: BTreeMap<String, Vec<&Table<'_>>> = BTreeMap::new();
    for table in &catalog.tables {
        qualified.insert(table.physical.to_ascii_lowercase(), table);
        let (_, name) = table
            .physical
            .rsplit_once('.')
            .expect("qualified catalog name");
        short
            .entry(name.to_ascii_lowercase())
            .or_default()
            .push(table);
    }

    let mut findings = Vec::new();
    let mut checked_tables = Vec::new();
    if catalog.next_page {
        let at = Location {
            table: None,
            column: None,
        };
        findings.push(at.finding(
            Unknown,
            "incomplete_catalog",
            "all pages",
            "next page available",
        ));
    }
    for expected in &contract.tables {
        let at = Location {
            table: Some(&expected.physical),
            column: None,
        };
        let key = expected.physical.to_ascii_lowercase();
        let is_short = !key.contains('.');
        let matching = if is_short {
            short.get(&key).map(Vec::as_slice).unwrap_or_default()
        } else {
            qualified
                .get(&key)
                .map(std::slice::from_ref)
                .unwrap_or_default()
        };
        let observed = match matching {
            [] if catalog.next_page || !catalog.is_list => {
                findings.push(at.finding(
                    Unknown,
                    "table_not_in_snapshot",
                    "present",
                    "unobserved",
                ));
                continue;
            }
            [] => {
                findings.push(at.finding(Violation, "missing_table", "present", "missing"));
                continue;
            }
            [table] if !is_short || !catalog.next_page => *table,
            [table] => {
                findings.push(at.finding(
                    Unknown,
                    "table_uniqueness_unknown",
                    "unique table",
                    table.physical.as_str(),
                ));
                continue;
            }
            tables => {
                let mut names: Vec<_> =
                    tables.iter().map(|table| table.physical.as_str()).collect();
                names.sort_unstable();
                findings.push(at.finding(Unknown, "ambiguous_table", "unique table", json!(names)));
                continue;
            }
        };
        checked_tables.push(json!({
            "contract_table": expected.physical,
            "catalog_table": observed.physical,
            "columns": if observed.columns.is_some() {
                expected.columns.iter().flatten().map(|c| c.physical).collect::<Vec<_>>()
            } else {
                Vec::new()
            },
        }));
        compare_columns(expected, observed, &mut findings);
    }

    let (status, code) = if findings.iter().any(|f| f.status == Violation) {
        ("violation", 1)
    } else if findings.is_empty() {
        ("match", 0)
    } else {
        ("unknown", 2)
    };
    Ok((
        json!({
            "status": status,
            "scope": {
                "checks": ["table_presence", "column_presence", "scalar_type", "required_nullability"],
                "catalog": if catalog.is_list { "list" } else { "single_table" },
                "catalog_has_next_page": catalog.next_page,
                "catalog_tables": catalog.tables.len(),
                "contract_tables": contract.tables.len(),
                "checked_tables": checked_tables,
            },
            "findings": findings,
            "warnings": contract.warnings.into_iter().chain(catalog.warnings).collect::<Vec<_>>(),
        }),
        code,
    ))
}
