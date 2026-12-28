use super::{
    check_headers, check_tables, flag, list, name, object, required_name, text, warn_fields,
    Column, Table, Tables,
};
use serde_json::Value;
use std::collections::BTreeSet;

pub(in crate::schema) fn looks_like_odcs(doc: &Value) -> bool {
    doc.get("kind").and_then(Value::as_str) == Some("DataContract")
        && doc.get("apiVersion").is_some()
}

fn odcs_scalar(value: &str) -> Option<&'static str> {
    match value {
        "string" => Some("string"),
        "boolean" => Some("boolean"),
        "integer" => Some("integer"),
        "number" => Some("number"),
        "date" => Some("date"),
        "timestamp" => Some("datetime"),
        _ => None,
    }
}

pub(super) fn parse_odcs(doc: &Value) -> Result<Tables<'_>, String> {
    let root = object(doc, "ODCS")?;
    if !looks_like_odcs(doc) || text(root, "apiVersion", "ODCS")? != Some("v3.1.0") {
        return Err("expected ODCS apiVersion v3.1.0 and kind DataContract".into());
    }
    let Some(schemas) = root.get("schema") else {
        return Err("ODCS.schema is required".into());
    };
    let schemas = list(schemas, "ODCS.schema")?;
    if schemas.is_empty() {
        return Err("ODCS.schema must contain at least one schema object".into());
    }
    let mut warnings = Vec::new();
    let mut tables = Vec::new();
    warn_fields(
        root,
        &[
            "quality",
            "slaProperties",
            "support",
            "roles",
            "team",
            "servers",
            "price",
            "customProperties",
        ],
        "ODCS",
        &mut warnings,
    );
    for (i, value) in schemas.iter().enumerate() {
        let at = format!("ODCS.schema[{i}]");
        let obj = object(value, &at)?;
        let logical = required_name(obj, "name", &at)?;
        let physical = name(obj, "physicalName", &at)?.unwrap_or(logical);
        warn_fields(
            obj,
            &[
                "quality",
                "relationships",
                "constraints",
                "customProperties",
                "logicalTypeOptions",
                "partitioned",
                "partitionKeyPosition",
            ],
            &at,
            &mut warnings,
        );
        let mut columns = Vec::new();
        let mut keys = Vec::new();
        let properties = obj
            .get("properties")
            .ok_or_else(|| format!("{at}.properties is required"))?;
        for (j, value) in list(properties, &format!("{at}.properties"))?
            .iter()
            .enumerate()
        {
            let path = format!("{at}.properties[{j}]");
            let col = object(value, &path)?;
            let col_name = required_name(col, "name", &path)?;
            let col_physical = name(col, "physicalName", &path)?.unwrap_or(col_name);
            let logical_type = text(col, "logicalType", &path)?;
            let scalar = logical_type.and_then(odcs_scalar);
            if scalar.is_none() {
                warnings.push(format!(
                    "{path}.logicalType: {} type; imported as string",
                    if logical_type.is_some() {
                        "unsupported"
                    } else {
                        "missing"
                    }
                ));
            }
            warn_fields(
                col,
                &[
                    "quality",
                    "relationships",
                    "constraints",
                    "foreignKey",
                    "references",
                    "logicalTypeOptions",
                    "properties",
                    "items",
                    "customProperties",
                    "partitioned",
                    "partitionKeyPosition",
                    "transformLogic",
                    "transformSourceObjects",
                    "transformDescription",
                    "encryptedName",
                    "classification",
                    "criticalDataElement",
                    "default",
                    "enum",
                    "pattern",
                    "minimum",
                    "maximum",
                ],
                &path,
                &mut warnings,
            );
            let position = col
                .get("primaryKeyPosition")
                .filter(|v| !v.is_null())
                .map(|v| {
                    v.as_i64()
                        .ok_or_else(|| format!("{path}.primaryKeyPosition must be an integer"))
                })
                .transpose()?;
            let is_key = flag(col, "primaryKey", &path)?.unwrap_or(false);
            if position.is_some_and(|p| p < -1 || p == 0 || (p > 0 && !is_key)) {
                return Err(format!(
                    "{path}.primaryKeyPosition conflicts with primaryKey or is out of range"
                ));
            }
            if is_key {
                keys.push((position.filter(|p| *p > 0), col_name));
            }
            columns.push(Column {
                name: col_name,
                physical: col_physical,
                business: name(col, "businessName", &path)?,
                description: text(col, "description", &path)?,
                scalar,
                nullable: Some(!flag(col, "required", &path)?.unwrap_or(false)),
                unique: flag(col, "unique", &path)?.unwrap_or(false),
            });
        }
        let mut positions = BTreeSet::new();
        if keys
            .iter()
            .filter_map(|(pos, _)| *pos)
            .any(|p| !positions.insert(p))
        {
            return Err(format!("{at}: duplicate primaryKeyPosition"));
        }
        if keys.len() > 1 && positions.len() != keys.len() {
            warnings.push(format!("{at}: composite primary key has missing positions; unpositioned columns follow positioned columns in declaration order"));
        }
        keys.sort_by_key(|(position, _)| (position.is_none(), *position));
        check_headers(&columns, &at)?;
        tables.push(Table {
            logical_name: Some(logical),
            physical: physical.to_owned(),
            business: name(obj, "businessName", &at)?,
            description: text(obj, "description", &at)?,
            columns: Some(columns),
            keys: keys.into_iter().map(|(_, key)| key).collect(),
        });
    }
    check_tables(&tables, "ODCS")?;
    Ok(Tables {
        tables,
        warnings,
        next_page: false,
        is_list: false,
    })
}

pub(in crate::schema) fn odcs_document(raw: &str) -> Result<Value, String> {
    // YAML Value rejects duplicate mapping keys before conversion to JSON Value.
    let doc: serde_yaml::Value = serde_yaml::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("ODCS: invalid YAML or JSON at {:?}", e.location()))?;
    serde_yaml::from_value(doc).map_err(|_| "ODCS: expected a JSON-compatible document".into())
}
