use super::{
    check_headers, check_tables, flag, list, name, object, required_name, text, warn_fields,
    Column, Object, Table, Tables,
};
use serde_json::Value;
use std::collections::BTreeSet;

fn looks_like_table(doc: &Value) -> bool {
    doc.get("full_name")
        .and_then(Value::as_str)
        .is_some_and(|name| name.split('.').count() == 3)
        || (doc.get("catalog_name").is_some()
            && doc.get("schema_name").is_some()
            && doc.get("name").is_some())
}

pub(in crate::schema) fn looks_like_unity(doc: &Value) -> bool {
    if ["entity_types", "relation_types", "ontology_anything_schema"]
        .iter()
        .any(|key| doc.get(key).is_some())
    {
        return false;
    }
    looks_like_table(doc)
        || doc
            .get("tables")
            .and_then(Value::as_array)
            .is_some_and(|tables| tables.iter().any(looks_like_table))
        || doc.as_object().is_some_and(|obj| {
            obj.keys()
                .all(|key| matches!(key.as_str(), "tables" | "next_page_token"))
                && (obj.contains_key("next_page_token")
                    || obj
                        .get("tables")
                        .and_then(Value::as_array)
                        .is_some_and(Vec::is_empty))
        })
}

fn unity_scalar(value: &str) -> Option<&'static str> {
    let base = value.split_once('(').map_or(value, |(base, _)| base);
    match base.trim().to_ascii_uppercase().as_str() {
        "STRING" | "CHAR" | "VARCHAR" => Some("string"),
        "BOOLEAN" => Some("boolean"),
        "BYTE" | "SHORT" | "INT" | "LONG" | "TINYINT" | "SMALLINT" | "INTEGER" | "BIGINT" => {
            Some("integer")
        }
        "FLOAT" | "DOUBLE" | "DECIMAL" => Some("number"),
        "DATE" => Some("date"),
        "TIMESTAMP" | "TIMESTAMP_NTZ" => Some("datetime"),
        _ => None,
    }
}

fn qualified_name(obj: &Object, at: &str) -> Result<String, String> {
    let parts = ["catalog_name", "schema_name", "name"].map(|key| name(obj, key, at));
    let [catalog, schema, table] = parts;
    let parts = [catalog?, schema?, table?];
    if let Some(full) = name(obj, "full_name", at)? {
        let full_parts: Vec<_> = full.split('.').collect();
        if full_parts.len() != 3
            || full_parts
                .iter()
                .any(|p| p.trim().is_empty() || p.trim() != *p)
        {
            return Err(format!("{at}.full_name must be catalog.schema.table"));
        }
        if parts
            .iter()
            .zip(full_parts)
            .any(|(part, full)| part.is_some_and(|part| !part.eq_ignore_ascii_case(full)))
        {
            return Err(format!(
                "{at}.full_name conflicts with catalog_name, schema_name or name"
            ));
        }
        return Ok(full.to_owned());
    }
    let [Some(catalog), Some(schema), Some(table)] = parts else {
        return Err(format!(
            "{at} needs full_name or all of catalog_name, schema_name and name"
        ));
    };
    if [catalog, schema, table]
        .iter()
        .any(|part| part.contains('.'))
    {
        return Err(format!(
            "{at}: qualified name components must not contain dots"
        ));
    }
    Ok(format!("{catalog}.{schema}.{table}"))
}

fn unity_keys<'a>(
    obj: &'a Object,
    columns: Option<&[Column<'a>]>,
    at: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<&'a str>, String> {
    let Some(raw) = obj.get("table_constraints").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let path = format!("{at}.table_constraints");
    let mut keys = Vec::new();
    for (i, raw) in list(raw, &path)?.iter().enumerate() {
        let path = format!("{path}[{i}]");
        let constraint = object(raw, &path)?;
        if constraint.len() != 1 {
            return Err(format!("{path} must declare one constraint"));
        }
        let Some(pk) = constraint.get("primary_key_constraint") else {
            let kind = [
                "foreign_key_constraint",
                "named_table_constraint",
                "unique_constraint",
                "check_constraint",
            ]
            .into_iter()
            .find(|key| constraint.contains_key(*key))
            .unwrap_or("table constraint");
            warnings.push(format!("{path}: unsupported {kind}"));
            continue;
        };
        if !keys.is_empty() {
            return Err(format!("{at}: multiple primary key declarations"));
        }
        let pk = object(pk, &path)?;
        warn_fields(pk, &["timeseries_columns", "rely"], &path, warnings);
        let raw_keys = pk
            .get("child_columns")
            .ok_or_else(|| format!("{path}.child_columns is required"))?;
        let mut seen = BTreeSet::new();
        for raw_key in list(raw_keys, &format!("{path}.child_columns"))? {
            let key = raw_key
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| format!("{path}.child_columns must contain nonblank strings"))?;
            if !seen.insert(key.to_lowercase()) {
                return Err(format!("{path}.child_columns contains duplicate columns"));
            }
            let column = match columns {
                Some(columns) => {
                    columns
                        .iter()
                        .find(|c| c.name.eq_ignore_ascii_case(key))
                        .ok_or_else(|| {
                            format!("{path}.child_columns refers to an undeclared column")
                        })?
                        .name
                }
                None => key,
            };
            keys.push(column);
        }
        if keys.is_empty() {
            return Err(format!("{path}.child_columns must not be empty"));
        }
    }
    if columns.is_none() && !keys.is_empty() {
        warnings.push(format!(
            "{at}: primary key could not be imported because columns were omitted"
        ));
        keys.clear();
    }
    Ok(keys)
}

pub(super) fn parse_unity(doc: &Value) -> Result<Tables<'_>, String> {
    let root = object(doc, "Unity Catalog")?;
    let is_list = root.contains_key("tables") || root.contains_key("next_page_token");
    let next_page =
        text(root, "next_page_token", "Unity Catalog")?.is_some_and(|token| !token.is_empty());
    let values = if is_list {
        match root.get("tables") {
            Some(v) => list(v, "Unity Catalog.tables")?,
            None if next_page => &[],
            None => return Err("Unity Catalog.tables is required for a list".into()),
        }
    } else {
        std::slice::from_ref(doc)
    };
    let mut warnings = Vec::new();
    let mut tables = Vec::new();
    if next_page {
        warnings.push("Unity Catalog: list is incomplete because it has a next page".into());
    }
    for (i, value) in values.iter().enumerate() {
        let at = format!("Unity Catalog.tables[{i}]");
        let obj = object(value, &at)?;
        let physical = qualified_name(obj, &at)?;
        warn_fields(obj, &["row_filter"], &at, &mut warnings);
        let columns = if let Some(raw) = obj.get("columns").filter(|v| !v.is_null()) {
            let mut columns = Vec::new();
            for (j, raw) in list(raw, &format!("{at}.columns"))?.iter().enumerate() {
                let path = format!("{at}.columns[{j}]");
                let col = object(raw, &path)?;
                let name = required_name(col, "name", &path)?;
                let type_name = text(col, "type_name", &path)?;
                let type_text = text(col, "type_text", &path)?;
                let scalar = type_name.or(type_text).and_then(unity_scalar);
                if scalar.is_none() {
                    warnings.push(format!(
                        "{path}: {} type; imported as string",
                        if type_name.or(type_text).is_some() {
                            "unsupported"
                        } else {
                            "missing"
                        }
                    ));
                }
                let has_type_parameters = type_text.is_some_and(|t| t.contains('('))
                    || type_name.is_some_and(|t| t.contains('('));
                if scalar.is_some()
                    && (has_type_parameters
                        || ["type_precision", "type_scale", "type_interval_type"]
                            .iter()
                            .any(|key| col.get(*key).is_some_and(|v| !v.is_null())))
                {
                    warnings.push(format!(
                        "{path}: physical type parameters were not imported"
                    ));
                }
                let nullable = flag(col, "nullable", &path)?;
                if nullable.is_none() {
                    warnings.push(format!(
                        "{path}.nullable: nullability omitted; imported as optional"
                    ));
                }
                warn_fields(
                    col,
                    &["mask", "default", "generation_expression", "identity"],
                    &path,
                    &mut warnings,
                );
                columns.push(Column {
                    name,
                    physical: name,
                    business: None,
                    description: text(col, "comment", &path)?,
                    scalar,
                    nullable,
                    unique: false,
                });
            }
            check_headers(&columns, &at)?;
            Some(columns)
        } else {
            warnings.push(format!("{at}: columns omitted"));
            None
        };
        let keys = unity_keys(obj, columns.as_deref(), &at, &mut warnings)?;
        tables.push(Table {
            logical_name: None,
            physical,
            business: None,
            description: text(obj, "comment", &at)?,
            columns,
            keys,
        });
    }
    check_tables(&tables, "Unity Catalog")?;
    Ok(Tables {
        tables,
        warnings,
        next_page,
        is_list,
    })
}

pub(in crate::schema) fn unity_document(raw: &str) -> Result<Value, String> {
    let raw = raw.trim_start_matches('\u{feff}');
    let value = serde_json::from_str(raw).map_err(|e| {
        format!(
            "Unity Catalog: invalid JSON at line {}, column {}",
            e.line(),
            e.column()
        )
    })?;
    serde_yaml::from_str::<serde_yaml::Value>(raw)
        .map_err(|_| "Unity Catalog: invalid or duplicate JSON keys".to_owned())?;
    Ok(value)
}
