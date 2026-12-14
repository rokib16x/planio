//! Custom fields and saved views: the types and pure logic shared by the
//! server (`repo::fields`), the API and the Leptos app (which filters, sorts
//! and groups loaded tasks with the same functions the server uses to
//! validate them).
//!
//! A value is one [`FieldValue`] whatever the field type: `text` (text, URL),
//! `number` (number, currency, percent), `date` (`YYYY-MM-DD`), `checked`
//! (checkbox), `teammate_id` (person) or `option_ids` (single select: one id;
//! multi select: any number). An empty value means "no value".

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

/// The type of a custom field (`CustomFieldType` in GraphQL).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FieldType {
    #[default]
    Text,
    Number,
    Currency,
    Percent,
    Date,
    SingleSelect,
    MultiSelect,
    Person,
    Checkbox,
    Url,
}

impl FieldType {
    pub const ALL: [FieldType; 10] = [
        FieldType::Text,
        FieldType::Number,
        FieldType::Currency,
        FieldType::Percent,
        FieldType::Date,
        FieldType::SingleSelect,
        FieldType::MultiSelect,
        FieldType::Person,
        FieldType::Checkbox,
        FieldType::Url,
    ];

    /// The stored name (`custom_fields.field_type`).
    pub fn as_str(self) -> &'static str {
        match self {
            FieldType::Text => "TEXT",
            FieldType::Number => "NUMBER",
            FieldType::Currency => "CURRENCY",
            FieldType::Percent => "PERCENT",
            FieldType::Date => "DATE",
            FieldType::SingleSelect => "SINGLE_SELECT",
            FieldType::MultiSelect => "MULTI_SELECT",
            FieldType::Person => "PERSON",
            FieldType::Checkbox => "CHECKBOX",
            FieldType::Url => "URL",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == s)
    }

    /// A label for menus.
    pub fn label(self) -> &'static str {
        match self {
            FieldType::Text => "Text",
            FieldType::Number => "Number",
            FieldType::Currency => "Currency",
            FieldType::Percent => "Percent",
            FieldType::Date => "Date",
            FieldType::SingleSelect => "Single-select",
            FieldType::MultiSelect => "Multi-select",
            FieldType::Person => "People",
            FieldType::Checkbox => "Checkbox",
            FieldType::Url => "URL",
        }
    }

    pub fn is_select(self) -> bool {
        matches!(self, FieldType::SingleSelect | FieldType::MultiSelect)
    }

    pub fn is_numeric(self) -> bool {
        matches!(
            self,
            FieldType::Number | FieldType::Currency | FieldType::Percent
        )
    }

    /// Fields that tasks can be grouped by (one bucket per value).
    pub fn groupable(self) -> bool {
        matches!(
            self,
            FieldType::SingleSelect | FieldType::MultiSelect | FieldType::Person
        ) || self == FieldType::Checkbox
    }
}

/// Option colors (design-token palette names).
pub const OPTION_COLORS: [&str; 10] = [
    "gray", "red", "orange", "yellow", "green", "teal", "blue", "cyan", "purple", "pink",
];

/// A task's value of a field (see the module docs).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FieldValue {
    pub text: Option<String>,
    pub number: Option<f64>,
    pub date: Option<String>,
    pub checked: Option<bool>,
    pub teammate_id: Option<String>,
    pub option_ids: Vec<String>,
}

impl FieldValue {
    /// No value at all (what clearing stores: nothing).
    pub fn is_empty(&self) -> bool {
        self.text.as_deref().is_none_or(|t| t.trim().is_empty())
            && self.number.is_none()
            && self.date.as_deref().is_none_or(str::is_empty)
            && self.checked != Some(true)
            && self.teammate_id.as_deref().is_none_or(str::is_empty)
            && self.option_ids.is_empty()
    }
}

/// Field-specific number display settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NumberFormat {
    /// `PLAIN` or `GROUPED`.
    pub format: String,
    pub unit: String,
    pub decimals: i32,
}

/// A number as the field shows it: `1,234.50 h`, `$12.00`, `45%`.
pub fn format_number(ty: FieldType, n: f64, f: &NumberFormat) -> String {
    let decimals = f.decimals.clamp(0, 6) as usize;
    let mut s = format!("{:.*}", decimals, n.abs());
    if f.format == "GROUPED" || ty == FieldType::Currency {
        let (int, frac) = match s.split_once('.') {
            Some((i, d)) => (i.to_owned(), format!(".{d}")),
            None => (s.clone(), String::new()),
        };
        let mut grouped = String::new();
        for (i, c) in int.chars().enumerate() {
            if i > 0 && (int.len() - i).is_multiple_of(3) {
                grouped.push(',');
            }
            grouped.push(c);
        }
        s = grouped + &frac;
    }
    let sign = if n < 0.0 { "-" } else { "" };
    match ty {
        FieldType::Percent => format!("{sign}{s}%"),
        FieldType::Currency => {
            let code = if f.unit.is_empty() { "USD" } else { &f.unit };
            match currency_symbol(code) {
                Some(sym) => format!("{sign}{sym}{s}"),
                None => format!("{sign}{s} {code}"),
            }
        }
        _ if f.unit.is_empty() => format!("{sign}{s}"),
        _ => format!("{sign}{s} {}", f.unit),
    }
}

/// Common currency symbols (other codes are shown after the amount).
pub fn currency_symbol(code: &str) -> Option<&'static str> {
    Some(match code.to_ascii_uppercase().as_str() {
        "USD" | "AUD" | "CAD" | "NZD" | "SGD" | "HKD" | "MXN" => "$",
        "EUR" => "€",
        "GBP" => "£",
        "JPY" | "CNY" => "¥",
        "INR" => "₹",
        "BDT" => "৳",
        "KRW" => "₩",
        "BRL" => "R$",
        "CHF" => "CHF ",
        _ => return None,
    })
}

/// Valid `http(s)` URL for a URL field.
pub fn valid_url(s: &str) -> bool {
    let s = s.trim();
    (s.starts_with("https://") || s.starts_with("http://"))
        && s.len() > 8
        && s.len() <= 2048
        && !s.chars().any(char::is_whitespace)
}

/// Valid `YYYY-MM-DD` date.
pub fn valid_date(s: &str) -> bool {
    chrono::NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").is_ok()
}

// ---------------------------------------------------------------------------
// Filters and sorting
// ---------------------------------------------------------------------------

/// Filter operators (`CustomFieldFilterOp`).
pub mod op {
    pub const IS_SET: &str = "IS_SET";
    pub const IS_NOT_SET: &str = "IS_NOT_SET";
    /// Text/URL contains `text` (case-insensitive).
    pub const CONTAINS: &str = "CONTAINS";
    /// Select/person value is one of `ids` (multi-select: has any of them).
    pub const ANY_OF: &str = "ANY_OF";
    pub const NONE_OF: &str = "NONE_OF";
    /// Multi-select has every one of `ids`.
    pub const ALL_OF: &str = "ALL_OF";
    /// Numbers in `[min, max]`, dates in `[from, to]` (open ends allowed).
    pub const RANGE: &str = "RANGE";
    pub const IS_CHECKED: &str = "IS_CHECKED";
    pub const IS_NOT_CHECKED: &str = "IS_NOT_CHECKED";
    pub const ALL: [&str; 9] = [
        IS_SET,
        IS_NOT_SET,
        CONTAINS,
        ANY_OF,
        NONE_OF,
        ALL_OF,
        RANGE,
        IS_CHECKED,
        IS_NOT_CHECKED,
    ];
}

/// A filter on one custom field (views, search, MCP).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FieldFilter {
    pub field_id: String,
    pub op: String,
    pub text: Option<String>,
    pub ids: Vec<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// `YYYY-MM-DD`
    pub from: Option<String>,
    /// `YYYY-MM-DD`
    pub to: Option<String>,
}

/// Which operators make sense for a field type.
pub fn ops_for(ty: FieldType) -> &'static [&'static str] {
    match ty {
        FieldType::Text | FieldType::Url => &[op::CONTAINS, op::IS_SET, op::IS_NOT_SET],
        FieldType::Number | FieldType::Currency | FieldType::Percent | FieldType::Date => {
            &[op::RANGE, op::IS_SET, op::IS_NOT_SET]
        }
        FieldType::SingleSelect | FieldType::Person => {
            &[op::ANY_OF, op::NONE_OF, op::IS_SET, op::IS_NOT_SET]
        }
        FieldType::MultiSelect => &[
            op::ANY_OF,
            op::ALL_OF,
            op::NONE_OF,
            op::IS_SET,
            op::IS_NOT_SET,
        ],
        FieldType::Checkbox => &[op::IS_CHECKED, op::IS_NOT_CHECKED],
    }
}

/// A filter that can't be applied to a field of type `ty`.
pub fn check_filter(ty: FieldType, f: &FieldFilter) -> Result<(), String> {
    if !ops_for(ty).contains(&f.op.as_str()) {
        return Err(format!(
            "the {} operator doesn't apply to a {} field",
            f.op,
            ty.label()
        ));
    }
    for d in [&f.from, &f.to].into_iter().flatten() {
        if !valid_date(d) {
            return Err(format!("dates must be YYYY-MM-DD, got {d:?}"));
        }
    }
    Ok(())
}

/// Whether a task's value (`None`: no value) passes the filter.
pub fn filter_matches(ty: FieldType, f: &FieldFilter, v: Option<&FieldValue>) -> bool {
    let v = v.filter(|v| !v.is_empty());
    let ids_of = |v: &FieldValue| -> Vec<String> {
        match ty {
            FieldType::Person => v.teammate_id.clone().into_iter().collect(),
            _ => v.option_ids.clone(),
        }
    };
    match f.op.as_str() {
        op::IS_SET => v.is_some(),
        op::IS_NOT_SET => v.is_none(),
        op::CONTAINS => {
            let needle = f.text.as_deref().unwrap_or_default().trim().to_lowercase();
            v.and_then(|v| v.text.as_ref())
                .is_some_and(|t| t.to_lowercase().contains(&needle))
        }
        op::ANY_OF => v.is_some_and(|v| ids_of(v).iter().any(|i| f.ids.contains(i))),
        op::NONE_OF => !v.is_some_and(|v| ids_of(v).iter().any(|i| f.ids.contains(i))),
        op::ALL_OF => v.is_some_and(|v| {
            let have = ids_of(v);
            f.ids.iter().all(|i| have.contains(i))
        }),
        op::RANGE => match ty {
            FieldType::Date => v.and_then(|v| v.date.as_deref()).is_some_and(|d| {
                f.from.as_deref().is_none_or(|from| d >= from)
                    && f.to.as_deref().is_none_or(|to| d <= to)
            }),
            _ => v
                .and_then(|v| v.number)
                .is_some_and(|n| f.min.is_none_or(|m| n >= m) && f.max.is_none_or(|m| n <= m)),
        },
        op::IS_CHECKED => v.is_some_and(|v| v.checked == Some(true)),
        op::IS_NOT_CHECKED => !v.is_some_and(|v| v.checked == Some(true)),
        _ => true,
    }
}

/// Order two values of a field; missing values always sort last (also when
/// descending). `option_rank` gives an option's position, `person_name` a
/// teammate's name.
pub fn compare_values(
    ty: FieldType,
    a: Option<&FieldValue>,
    b: Option<&FieldValue>,
    desc: bool,
    option_rank: &dyn Fn(&str) -> f64,
    person_name: &dyn Fn(&str) -> String,
) -> Ordering {
    let a = a.filter(|v| !v.is_empty());
    let b = b.filter(|v| !v.is_empty());
    let (a, b) = match (a, b) {
        (None, None) => return Ordering::Equal,
        (None, Some(_)) => return Ordering::Greater,
        (Some(_), None) => return Ordering::Less,
        (Some(a), Some(b)) => (a, b),
    };
    let o = match ty {
        FieldType::Text | FieldType::Url => a
            .text
            .as_deref()
            .unwrap_or_default()
            .to_lowercase()
            .cmp(&b.text.as_deref().unwrap_or_default().to_lowercase()),
        FieldType::Number | FieldType::Currency | FieldType::Percent => a
            .number
            .unwrap_or_default()
            .partial_cmp(&b.number.unwrap_or_default())
            .unwrap_or(Ordering::Equal),
        FieldType::Date => a.date.cmp(&b.date),
        FieldType::Checkbox => b.checked.cmp(&a.checked),
        FieldType::Person => person_name(a.teammate_id.as_deref().unwrap_or_default())
            .to_lowercase()
            .cmp(&person_name(b.teammate_id.as_deref().unwrap_or_default()).to_lowercase()),
        FieldType::SingleSelect | FieldType::MultiSelect => {
            let rank = |v: &FieldValue| {
                v.option_ids
                    .iter()
                    .map(|o| option_rank(o))
                    .fold(f64::INFINITY, f64::min)
            };
            rank(a).partial_cmp(&rank(b)).unwrap_or(Ordering::Equal)
        }
    };
    if desc { o.reverse() } else { o }
}

/// The group keys of a value (group-by): option ids, the teammate id, or
/// `"checked"`; an empty list means the "No value" group.
pub fn group_keys(ty: FieldType, v: Option<&FieldValue>) -> Vec<String> {
    let Some(v) = v.filter(|v| !v.is_empty()) else {
        return Vec::new();
    };
    match ty {
        FieldType::SingleSelect => v.option_ids.iter().take(1).cloned().collect(),
        FieldType::MultiSelect => v.option_ids.clone(),
        FieldType::Person => v.teammate_id.clone().into_iter().collect(),
        FieldType::Checkbox if v.checked == Some(true) => vec!["checked".into()],
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// Saved views
// ---------------------------------------------------------------------------

/// View types a saved view can open.
pub const VIEW_KINDS: [&str; 4] = ["list", "board", "calendar", "timeline"];

/// Sorting by a custom field (wins over the built-in sort).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FieldSort {
    pub field_id: String,
    pub desc: bool,
}

/// A list column of a saved view: a built-in column type (`ASSIGNEE`,
/// `DUE_DATE`, …) or a custom field id.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ViewColumn {
    pub key: String,
    pub visible: bool,
    pub width: String,
    pub order: i32,
}

/// What a saved view remembers (stored as `saved_views.config`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ViewConfig {
    /// `TaskListCompletedStatusCode` (empty: keep the current one).
    pub completed: String,
    /// `TaskListSortStatusCode` (empty: keep the current one).
    pub sort: String,
    pub field_sort: Option<FieldSort>,
    pub filters: Vec<FieldFilter>,
    /// Group by this custom field (select, person or checkbox).
    pub group_by: Option<String>,
    pub columns: Vec<ViewColumn>,
    /// Custom fields shown on board cards.
    pub board_fields: Vec<String>,
}

/// Limits of a stored view config.
pub const MAX_VIEW_FILTERS: usize = 20;
pub const MAX_VIEW_COLUMNS: usize = 80;

impl ViewConfig {
    /// Structural checks (field types are checked by the server).
    pub fn check(&self) -> Result<(), String> {
        if self.filters.len() > MAX_VIEW_FILTERS {
            return Err(format!("a view has at most {MAX_VIEW_FILTERS} filters"));
        }
        if self.columns.len() > MAX_VIEW_COLUMNS || self.board_fields.len() > MAX_VIEW_COLUMNS {
            return Err(format!("a view has at most {MAX_VIEW_COLUMNS} columns"));
        }
        for f in &self.filters {
            if !op::ALL.contains(&f.op.as_str()) {
                return Err(format!("unknown filter operator {:?}", f.op));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(n: f64) -> FieldValue {
        FieldValue {
            number: Some(n),
            ..Default::default()
        }
    }

    #[test]
    fn numbers_format() {
        let f = NumberFormat {
            format: "GROUPED".into(),
            unit: "h".into(),
            decimals: 2,
        };
        assert_eq!(format_number(FieldType::Number, 1234.5, &f), "1,234.50 h");
        let plain = NumberFormat::default();
        assert_eq!(format_number(FieldType::Number, -12.0, &plain), "-12");
        assert_eq!(format_number(FieldType::Percent, 45.0, &plain), "45%");
        let usd = NumberFormat {
            unit: "USD".into(),
            decimals: 2,
            ..Default::default()
        };
        assert_eq!(
            format_number(FieldType::Currency, 1200.0, &usd),
            "$1,200.00"
        );
        let chf = NumberFormat {
            unit: "SEK".into(),
            ..Default::default()
        };
        assert_eq!(format_number(FieldType::Currency, 5.0, &chf), "5 SEK");
    }

    #[test]
    fn filters() {
        let range = FieldFilter {
            field_id: "f".into(),
            op: op::RANGE.into(),
            min: Some(2.0),
            max: Some(5.0),
            ..Default::default()
        };
        assert!(filter_matches(FieldType::Number, &range, Some(&num(3.0))));
        assert!(!filter_matches(FieldType::Number, &range, Some(&num(6.0))));
        assert!(!filter_matches(FieldType::Number, &range, None));
        let multi = FieldValue {
            option_ids: vec!["a".into(), "b".into()],
            ..Default::default()
        };
        let all = FieldFilter {
            op: op::ALL_OF.into(),
            ids: vec!["a".into(), "b".into()],
            ..Default::default()
        };
        assert!(filter_matches(FieldType::MultiSelect, &all, Some(&multi)));
        let none = FieldFilter {
            op: op::NONE_OF.into(),
            ids: vec!["c".into()],
            ..Default::default()
        };
        assert!(filter_matches(FieldType::MultiSelect, &none, Some(&multi)));
        assert!(filter_matches(FieldType::MultiSelect, &none, None));
        let set = FieldFilter {
            op: op::IS_NOT_SET.into(),
            ..Default::default()
        };
        assert!(filter_matches(
            FieldType::Text,
            &set,
            Some(&FieldValue {
                text: Some("  ".into()),
                ..Default::default()
            })
        ));
        assert!(check_filter(FieldType::Checkbox, &range).is_err());
        assert!(check_filter(FieldType::Number, &range).is_ok());
    }

    #[test]
    fn sorting_puts_missing_last() {
        let rank = |_: &str| 0.0;
        let name = |s: &str| s.to_owned();
        let v = num(1.0);
        assert_eq!(
            compare_values(FieldType::Number, None, Some(&v), true, &rank, &name),
            Ordering::Greater
        );
        assert_eq!(
            compare_values(
                FieldType::Number,
                Some(&num(1.0)),
                Some(&num(2.0)),
                true,
                &rank,
                &name
            ),
            Ordering::Greater
        );
    }

    #[test]
    fn view_config_roundtrip() {
        let c: ViewConfig = serde_json::from_str(
            r#"{"sort":"DUE_DATE","filters":[{"fieldId":"x","op":"IS_SET"}]}"#,
        )
        .unwrap();
        assert_eq!(c.sort, "DUE_DATE");
        assert!(c.check().is_ok());
        assert!(valid_url("https://example.com/a"));
        assert!(!valid_url("javascript:alert(1)"));
    }
}
