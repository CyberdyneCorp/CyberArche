//! Collection aggregate (collections-foundation spec).
//!
//! A collection is a named property schema plus views over its rows. A row is a
//! full `Document`, so this module holds only the schema, the views, and the pure
//! `apply_view` query over documents the application layer supplies.

use crate::documents::Document;
use crate::error::DomainResult;
use crate::ids::{CollectionId, TenantId, WorkspaceId};
use crate::pyvalue::{parse_float, py_eq, py_str};
use crate::text::valid_name;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Ordering;

pub const MAX_NAME_LENGTH: usize = 200;

/// Reads a row's document title instead of a stored property value.
pub const TITLE_PROPERTY: &str = "__title__";

pub const FILTER_OPS: [&str; 7] = ["eq", "neq", "contains", "gt", "lt", "is_empty", "not_empty"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PropertyType {
    Text,
    Number,
    Select,
    MultiSelect,
    Date,
    Checkbox,
    Url,
    /// Read-only, computed from `PropertyDef::formula`.
    Formula,
    /// A list of linked document ids in another collection.
    Relation,
    /// Read-only aggregate over a relation's linked rows.
    Rollup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewKind {
    Table,
    Board,
    Gallery,
    Calendar,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PropertyDef {
    pub id: String,
    pub name: String,
    pub kind: PropertyType,
    /// Allowed options for select and multi-select.
    pub options: Vec<String>,
    pub formula: String,
    pub relation_collection_id: String,
    /// The relation property on this collection that a rollup follows.
    pub rollup_relation_property_id: String,
    /// The target property a rollup aggregates; may be `TITLE_PROPERTY`.
    pub rollup_target_property_id: String,
    pub rollup_function: String,
    /// Reminder lead time in minutes for dates; -1 means no reminder.
    pub reminder_minutes: i32,
}

impl PropertyDef {
    pub fn new(id: impl Into<String>, name: impl Into<String>, kind: PropertyType) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            kind,
            options: Vec::new(),
            formula: String::new(),
            relation_collection_id: String::new(),
            rollup_relation_property_id: String::new(),
            rollup_target_property_id: String::new(),
            rollup_function: String::new(),
            reminder_minutes: -1,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Filter {
    pub property_id: String,
    pub op: String,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sort {
    pub property_id: String,
    /// "asc" or "desc".
    pub direction: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub id: String,
    pub name: String,
    pub kind: ViewKind,
    pub filters: Vec<Filter>,
    pub sorts: Vec<Sort>,
    pub group_by: Option<String>,
    pub date_by: Option<String>,
}

impl View {
    pub fn new(id: impl Into<String>, name: impl Into<String>, kind: ViewKind) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            kind,
            filters: Vec::new(),
            sorts: Vec::new(),
            group_by: None,
            date_by: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Collection {
    pub id: CollectionId,
    pub tenant_id: TenantId,
    pub workspace_id: WorkspaceId,
    pub name: String,
    pub properties: Vec<PropertyDef>,
    pub views: Vec<View>,
    pub created_at: DateTime<Utc>,
}

impl Collection {
    /// A new collection: an empty schema and one default table view.
    pub fn with_default_view(
        id: CollectionId,
        tenant_id: TenantId,
        workspace_id: WorkspaceId,
        name: &str,
        view_id: &str,
        created_at: DateTime<Utc>,
    ) -> DomainResult<Self> {
        Ok(Self {
            id,
            tenant_id,
            workspace_id,
            name: valid_name("collection", name, MAX_NAME_LENGTH)?,
            properties: Vec::new(),
            views: vec![View::new(view_id, "Table", ViewKind::Table)],
            created_at,
        })
    }

    pub fn with_name(mut self, name: &str) -> DomainResult<Self> {
        self.name = valid_name("collection", name, MAX_NAME_LENGTH)?;
        Ok(self)
    }

    pub fn property(&self, property_id: &str) -> Option<&PropertyDef> {
        self.properties
            .iter()
            .find(|property| property.id == property_id)
    }

    pub fn view(&self, view_id: &str) -> Option<&View> {
        self.views.iter().find(|view| view.id == view_id)
    }
}

/// Keeps the rows matching all filters, ordered by the view's sorts.
pub fn apply_view(rows: Vec<Document>, view: &View) -> Vec<Document> {
    let mut rows: Vec<Document> = rows
        .into_iter()
        .filter(|row| view.filters.iter().all(|filter| matches(row, filter)))
        .collect();
    for sort in view.sorts.iter().rev() {
        let descending = sort.direction == "desc";
        rows.sort_by_cached_key(|row| SortKey::new(row_value(row, &sort.property_id), descending));
    }
    rows
}

fn row_value(row: &Document, property_id: &str) -> Value {
    if property_id == TITLE_PROPERTY {
        return Value::String(row.title.clone());
    }
    row.properties
        .get(property_id)
        .cloned()
        .unwrap_or(Value::Null)
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        _ => false,
    }
}

fn matches(row: &Document, filter: &Filter) -> bool {
    let value = row_value(row, &filter.property_id);
    match filter.op.as_str() {
        "is_empty" => is_empty(&value),
        "not_empty" => !is_empty(&value),
        "contains" => contains(&value, &filter.value),
        "eq" => compare(&value, &filter.value) == Ordering::Equal,
        "neq" => compare(&value, &filter.value) != Ordering::Equal,
        "gt" => compare(&value, &filter.value) == Ordering::Greater,
        "lt" => compare(&value, &filter.value) == Ordering::Less,
        _ => false,
    }
}

/// Membership for lists; case-insensitive substring for everything else.
fn contains(value: &Value, needle: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().any(|item| py_eq(item, needle)),
        Value::Null => false,
        _ => py_str(value)
            .to_lowercase()
            .contains(&py_str(needle).to_lowercase()),
    }
}

fn as_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => parse_float(text),
        _ => None,
    }
}

/// Numeric when both sides parse as numbers, else case-insensitive text.
fn compare(left: &Value, right: &Value) -> Ordering {
    if let (Some(a), Some(b)) = (as_number(left), as_number(right)) {
        return a.partial_cmp(&b).unwrap_or(Ordering::Equal);
    }
    let text = |value: &Value| match value {
        Value::Null => String::new(),
        other => py_str(other).to_lowercase(),
    };
    text(left).cmp(&text(right))
}

/// Empty values first, then numbers, then text. Ties keep the input order in
/// both directions.
#[derive(PartialEq)]
struct SortKey {
    rank: u8,
    number: f64,
    text: String,
    descending: bool,
}

impl SortKey {
    fn new(value: Value, descending: bool) -> Self {
        let key = |rank, number, text| Self {
            rank,
            number,
            text,
            descending,
        };
        if is_empty(&value) {
            return key(0, 0.0, String::new());
        }
        match as_number(&value) {
            // Adding zero turns -0.0 into 0.0, which must sort as equal.
            Some(number) => key(1, number + 0.0, String::new()),
            None => key(2, 0.0, py_str(&value).to_lowercase()),
        }
    }
}

impl Eq for SortKey {}

impl PartialOrd for SortKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SortKey {
    fn cmp(&self, other: &Self) -> Ordering {
        let order = self
            .rank
            .cmp(&other.rank)
            .then_with(|| self.number.total_cmp(&other.number))
            .then_with(|| self.text.cmp(&other.text));
        if self.descending {
            order.reverse()
        } else {
            order
        }
    }
}
