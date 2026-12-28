//! Offline adapters for ODCS and Unity Catalog table metadata.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

use super::{EntityTypeDef, OntologySchema, PropertyDef, SchemaConstraint};
use crate::serializer::auto_ontology_mcp::{column_name, pluralize_table};

mod compare;
mod odcs;
mod unity;

pub use compare::compare;
pub(super) use odcs::{looks_like_odcs, odcs_document};
pub(super) use unity::{looks_like_unity, unity_document};

type Object = Map<String, Value>;

struct Table<'a> {
    logical_name: Option<&'a str>,
    physical: String,
    business: Option<&'a str>,
    description: Option<&'a str>,
    columns: Option<Vec<Column<'a>>>,
    keys: Vec<&'a str>,
}

impl Table<'_> {
    fn name(&self) -> &str {
        self.logical_name.unwrap_or(&self.physical)
    }
}

struct Column<'a> {
    name: &'a str,
    physical: &'a str,
    business: Option<&'a str>,
    description: Option<&'a str>,
    scalar: Option<&'static str>,
    nullable: Option<bool>,
    unique: bool,
}

struct Tables<'a> {
    tables: Vec<Table<'a>>,
    warnings: Vec<String>,
    next_page: bool,
    is_list: bool,
}

fn object<'a>(value: &'a Value, at: &str) -> Result<&'a Object, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{at} must be an object"))
}

fn list<'a>(value: &'a Value, at: &str) -> Result<&'a [Value], String> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| format!("{at} must be an array"))
}

fn text<'a>(obj: &'a Object, key: &str, at: &str) -> Result<Option<&'a str>, String> {
    obj.get(key)
        .filter(|v| !v.is_null())
        .map(|v| {
            v.as_str()
                .ok_or_else(|| format!("{at}.{key} must be a string"))
        })
        .transpose()
}

fn name<'a>(obj: &'a Object, key: &str, at: &str) -> Result<Option<&'a str>, String> {
    text(obj, key, at)?
        .map(|v| {
            if v.trim().is_empty() || v.trim() != v || v.chars().any(char::is_control) {
                Err(format!("{at}.{key} must be a nonblank name without surrounding whitespace or control characters"))
            } else {
                Ok(v)
            }
        })
        .transpose()
}

fn required_name<'a>(obj: &'a Object, key: &str, at: &str) -> Result<&'a str, String> {
    name(obj, key, at)?.ok_or_else(|| format!("{at}.{key} is required"))
}

fn flag(obj: &Object, key: &str, at: &str) -> Result<Option<bool>, String> {
    obj.get(key)
        .filter(|v| !v.is_null())
        .map(|v| {
            v.as_bool()
                .ok_or_else(|| format!("{at}.{key} must be a boolean"))
        })
        .transpose()
}

fn warn_fields(obj: &Object, fields: &[&str], at: &str, warnings: &mut Vec<String>) {
    for field in fields {
        if obj.get(*field).is_some_and(|v| {
            !v.is_null()
                && !v.as_array().is_some_and(Vec::is_empty)
                && !v.as_object().is_some_and(Map::is_empty)
        }) {
            warnings.push(format!(
                "{at}.{field}: unsupported rule or metadata was not imported"
            ));
        }
    }
}

fn check_headers(columns: &[Column<'_>], at: &str) -> Result<(), String> {
    let mut names = BTreeMap::new();
    let mut store_names = BTreeSet::new();
    for (i, col) in columns.iter().enumerate() {
        if !store_names.insert(column_name(col.name)) {
            return Err(format!(
                "{at}: conflicting store column name at column index {i}"
            ));
        }
        for alias in [Some(col.name), Some(col.physical), col.business]
            .into_iter()
            .flatten()
        {
            if names
                .insert(alias.to_lowercase(), i)
                .is_some_and(|previous| previous != i)
            {
                return Err(format!(
                    "{at}: conflicting column name or alias at column index {i}"
                ));
            }
        }
    }
    Ok(())
}

fn check_tables(tables: &[Table<'_>], format: &str) -> Result<(), String> {
    let mut names = BTreeMap::new();
    let mut store_names = BTreeSet::new();
    for (i, table) in tables.iter().enumerate() {
        for name in [table.name(), &table.physical] {
            if names
                .insert(name.to_lowercase(), i)
                .is_some_and(|previous| previous != i)
            {
                return Err(format!(
                    "{format}: conflicting logical or physical table name at table index {i}"
                ));
            }
        }
        if !store_names.insert(pluralize_table(table.name())) {
            return Err(format!(
                "{format}: conflicting store table name at table index {i}"
            ));
        }
    }
    Ok(())
}

fn aliases(name: &str, values: [Option<&str>; 2]) -> Vec<String> {
    let mut aliases = Vec::new();
    for value in values.into_iter().flatten() {
        if value != name && !aliases.iter().any(|alias| alias == value) {
            aliases.push(value.to_owned());
        }
    }
    aliases
}

fn to_schema(input: Tables<'_>) -> (OntologySchema, Vec<String>) {
    let mut schema = OntologySchema::default();
    for table in input.tables {
        let name = table.name().to_owned();
        let mut properties = BTreeMap::new();
        for col in table.columns.into_iter().flatten() {
            properties.insert(
                col.name.to_owned(),
                PropertyDef {
                    prop_type: col.scalar.unwrap_or("string").into(),
                    required: col.nullable == Some(false),
                    description: col.description.map(str::to_owned),
                    enum_values: None,
                    unit: None,
                    aliases: aliases(col.name, [Some(col.physical), col.business]),
                },
            );
            if col.unique {
                schema.constraints.push(SchemaConstraint {
                    kind: "unique".into(),
                    target: format!("{name}.{}", col.name),
                    params: if name.contains('.') {
                        json!({ "property": col.name })
                    } else {
                        Value::Null
                    },
                });
            }
        }
        schema.entity_types.push(EntityTypeDef {
            synonyms: aliases(&name, [Some(&table.physical), table.business]),
            name,
            description: table.description.map(str::to_owned),
            properties,
            keys: table.keys.into_iter().map(str::to_owned).collect(),
            related_synonyms: Vec::new(),
            broad_synonyms: Vec::new(),
            narrow_synonyms: Vec::new(),
            label: None,
            iri: None,
            iri_source: None,
            same_as: Vec::new(),
            subclass_of: None,
            disjoint_with: Vec::new(),
            partition_key: Vec::new(),
            implied_name: false,
        });
    }
    (schema, input.warnings)
}

pub(super) fn odcs_schema(doc: &Value) -> Result<(OntologySchema, Vec<String>), String> {
    Ok(to_schema(odcs::parse_odcs(doc)?))
}

pub(super) fn unity_schema(doc: &Value) -> Result<(OntologySchema, Vec<String>), String> {
    Ok(to_schema(unity::parse_unity(doc)?))
}
