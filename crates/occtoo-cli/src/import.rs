use std::collections::BTreeMap;
use std::path::Path;

use apache_avro::types::Value as AvroValue;
use calamine::DataRef;
use occtoo::{EntryValue, PropertyType, SourceEntry, SourceProperty};
use serde_json::{Number, Value};

const MAX_NAME: usize = 256;
const DAY_MILLIS: i64 = 86_400_000;

/// The file formats `sources import` reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Csv,
    Xlsx,
    Avro,
}

/// One row of a file, the header row included. A cell is the JSON value closest to what the
/// file holds: CSV has text only, Excel and Avro keep numbers and booleans.
#[derive(Debug)]
pub struct Row {
    /// Where the row is in the file, counted from 1.
    pub number: u64,
    pub cells: Vec<Value>,
    /// How far into the file the row is, in the unit of the total the reader gave.
    pub done: u64,
}

/// A column of a file: the property it fills and, for a `name(language)` header, the language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub index: usize,
    pub property: String,
    pub language: Option<String>,
}

/// The format a file name stands for.
pub fn format(path: &Path) -> Option<Format> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "csv" | "tsv" | "txt" => Some(Format::Csv),
        "xlsx" | "xlsm" => Some(Format::Xlsx),
        "avro" => Some(Format::Avro),
        _ => None,
    }
}

/// What separates the values of a CSV file, told from its header line: the candidate that
/// occurs most, a comma when none does.
pub fn delimiter(header_line: &str) -> u8 {
    b",;\t|"
        .iter()
        .copied()
        .map(|candidate| (candidate, header_line.matches(candidate as char).count()))
        .filter(|(_, count)| *count > 0)
        // The first of equally frequent candidates wins, as `max_by_key` would take the last.
        .rev()
        .max_by_key(|(_, count)| *count)
        .map_or(b',', |(candidate, _)| candidate)
}

/// Where the entry id is in a row: the column named `id`, ignoring case, or else the first one.
pub fn id_column(header: &[Value]) -> usize {
    header
        .iter()
        .position(|name| text(name).eq_ignore_ascii_case("id"))
        .unwrap_or(0)
}

/// The property columns of a header row, or everything that is wrong with the header. Column
/// `id` holds the entry id; every other one is named `property` or `property(language)`.
pub fn columns(header: &[Value], id: usize) -> Result<Vec<Column>, Vec<String>> {
    let names: Vec<(usize, String)> = header
        .iter()
        .map(text)
        .enumerate()
        .filter(|(index, name)| *index != id && !name.is_empty())
        .collect();
    let no_id = header
        .get(id)
        .is_none_or(|cell| text(cell).is_empty())
        .then(|| "The first column, which holds the entry id, has no header.".to_owned());
    let bad_names = names.iter().filter_map(|(index, name)| {
        name_error(name, char::is_ascii_alphabetic, "a letter")
            .map(|error| format!("Column {} header `{name}` {error}", index + 1))
    });
    let repeated = names
        .iter()
        .enumerate()
        .filter(|(position, (_, name))| {
            names
                .iter()
                .take(*position)
                .any(|(_, earlier)| earlier == name)
        })
        .map(|(_, (_, name))| format!("Column header `{name}` is used more than once."));
    let errors: Vec<String> = no_id.into_iter().chain(bad_names).chain(repeated).collect();
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(names
        .into_iter()
        .map(|(index, name)| match localized(&name) {
            Some((property, language)) => Column {
                index,
                property: property.to_owned(),
                language: Some(language.to_owned()),
            },
            None => Column {
                index,
                property: name,
                language: None,
            },
        })
        .collect())
}

/// Splits `name(language)` into its two parts.
fn localized(name: &str) -> Option<(&str, &str)> {
    let (property, rest) = name.split_once('(')?;
    let language = rest.strip_suffix(')')?;
    let is_property = property.starts_with(|first: char| first.is_ascii_alphabetic())
        && property
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_');
    let is_language = !language.is_empty()
        && language
            .chars()
            .all(|character| character.is_ascii_alphabetic() || "_/:|-".contains(character));
    (is_property && is_language).then_some((property, language))
}

fn name_error(name: &str, first: fn(&char) -> bool, first_kind: &str) -> Option<String> {
    let allowed =
        |character: char| character.is_ascii_alphanumeric() || "-_/():|".contains(character);
    match name.chars().next() {
        _ if name.len() > MAX_NAME => Some(format!("is longer than {MAX_NAME} characters.")),
        Some(start) if !first(&start) => Some(format!("must start with {first_kind}.")),
        _ if !name.chars().all(allowed) => Some(
            "has characters other than letters, digits, `_`, `-`, `/`, `:`, `|` and parentheses."
                .to_owned(),
        ),
        _ => None,
    }
}

/// A cell as trimmed text. Empty for a cell without a value.
pub fn text(cell: &Value) -> String {
    match cell {
        Value::Null => String::new(),
        Value::String(text) => text.trim().trim_start_matches('\u{feff}').to_owned(),
        other => other.to_string(),
    }
}

/// The entry a row stands for, or everything that is wrong with the row. `id_column` is where
/// the entry id is. `properties` are the properties of the source by lowercase id: a value is
/// read as the type of its property.
pub fn entry(
    cells: &[Value],
    id_column: usize,
    columns: &[Column],
    properties: &BTreeMap<String, &SourceProperty>,
) -> Result<SourceEntry, Vec<String>> {
    let id = cells.get(id_column).map(text).unwrap_or_default();
    if id.is_empty() {
        return Err(vec!["The entry id is missing.".to_owned()]);
    }
    let id_error = name_error(&id, char::is_ascii_alphanumeric, "a letter or a digit")
        .map(|error| format!("The entry id `{id}` {error}"));
    let stray = cells
        .iter()
        .enumerate()
        .any(|(index, cell)| {
            index != id_column
                && !text(cell).is_empty()
                && columns.iter().all(|column| column.index != index)
        })
        .then(|| "The row has a value in a column without a header.".to_owned());
    let read = row_values(cells, columns, properties);
    let errors: Vec<String> = id_error
        .into_iter()
        .chain(stray)
        .chain(read.as_ref().err().into_iter().flatten().cloned())
        .collect();
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(SourceEntry {
        id,
        properties: read.unwrap_or_default(),
    })
}

/// The values a row gives the properties its columns stand for, or every value that does not
/// fit its property.
pub fn row_values(
    cells: &[Value],
    columns: &[Column],
    properties: &BTreeMap<String, &SourceProperty>,
) -> Result<Vec<EntryValue>, Vec<String>> {
    let read: Vec<Result<Vec<EntryValue>, String>> = columns
        .iter()
        .map(|column| {
            let property = properties.get(&column.property.to_lowercase()).copied();
            values(
                column,
                cells.get(column.index).unwrap_or(&Value::Null),
                property,
            )
        })
        .collect();
    let errors: Vec<String> = read
        .iter()
        .filter_map(|values| values.clone().err())
        .collect();
    match errors.is_empty() {
        true => Ok(read.into_iter().flatten().flatten().collect()),
        false => Err(errors),
    }
}

/// The values a cell gives its property: one, none for an empty cell of a property the source
/// does not have yet, or one per language when the cell maps languages to values.
fn values(
    column: &Column,
    cell: &Value,
    property: Option<&SourceProperty>,
) -> Result<Vec<EntryValue>, String> {
    let kind = property.and_then(|property| property.kind);
    let separator = property.and_then(|property| property.delimiter.as_deref());
    let value = |cell: &Value, language: Option<&str>| {
        typed(cell, kind, separator)
            .map(|value| {
                value.map(|value| EntryValue {
                    id: column.property.clone(),
                    value,
                    language: language.map(str::to_owned),
                })
            })
            .map_err(|error| format!("{}: {error}", column.property))
    };
    match (cell, &column.language) {
        (Value::Object(by_language), None) => by_language
            .iter()
            .map(|(language, cell)| value(cell, Some(language)))
            .collect::<Result<Vec<_>, _>>()
            .map(|values| values.into_iter().flatten().collect()),
        _ => value(cell, column.language.as_deref()).map(|value| value.into_iter().collect()),
    }
}

/// A cell as the JSON value the API takes for a property of type `kind`. An empty cell clears
/// the value (`null`), or is left out (`None`) when the property has no type to clear by.
pub fn typed(
    cell: &Value,
    kind: Option<PropertyType>,
    separator: Option<&str>,
) -> Result<Option<Value>, String> {
    let kind = kind.filter(|kind| *kind != PropertyType::Unknown);
    let shown = text(cell);
    if shown.is_empty() {
        return Ok(kind.map(|_| Value::Null));
    }
    let wrong = |expected: &str| Err(format!("`{shown}` is not {expected}"));
    let value = match (kind, cell) {
        (None | Some(PropertyType::Unknown), _) => cell.clone(),
        (Some(PropertyType::List | PropertyType::LocalizedList), Value::Array(items)) => {
            Value::Array(items.iter().map(text).map(Value::String).collect())
        }
        (Some(PropertyType::List | PropertyType::LocalizedList), _) => Value::Array(
            shown
                .split(
                    separator
                        .filter(|separator| !separator.is_empty())
                        .unwrap_or(","),
                )
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(|item| Value::String(item.to_owned()))
                .collect(),
        ),
        (Some(_), Value::Array(_) | Value::Object(_)) => return wrong("a single value"),
        (
            Some(
                PropertyType::Text
                | PropertyType::LocalizedText
                | PropertyType::Timestamp
                | PropertyType::Wildcard,
            ),
            _,
        ) => Value::String(shown),
        (Some(PropertyType::Boolean), _) => match shown.to_ascii_lowercase().as_str() {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => return wrong("true or false"),
        },
        (Some(PropertyType::Integer), _) => match whole(cell).or_else(|| shown.parse().ok()) {
            Some(number) => Value::Number(number.into()),
            None => return wrong("a whole number"),
        },
        (Some(PropertyType::Decimal), Value::Number(_)) => cell.clone(),
        (Some(PropertyType::Decimal), _) => match shown.parse().ok().and_then(Number::from_f64) {
            Some(number) => Value::Number(number),
            None => return wrong("a number"),
        },
    };
    Ok(Some(value))
}

/// A JSON number as a whole number, when it is one.
fn whole(cell: &Value) -> Option<i64> {
    cell.as_i64().or_else(|| {
        cell.as_f64()
            .filter(|number| number.fract() == 0.0 && number.abs() < 9e15)
            .map(|number| number as i64)
    })
}

/// The entry of a request that a validation message is about: 3 for `entries[3].id`.
pub fn entry_index(place: &str) -> Option<usize> {
    place
        .strip_prefix("entries[")?
        .split_once(']')?
        .0
        .parse()
        .ok()
}

/// An Excel cell as a JSON value. A date becomes an RFC 3339 timestamp in UTC, as Excel does
/// not store a time zone. A cell with an error holds the text of the error, such as `#DIV/0!`.
pub fn excel_cell(cell: &DataRef) -> Value {
    match cell {
        DataRef::Empty => Value::Null,
        DataRef::Int(number) => Value::Number((*number).into()),
        DataRef::Float(number) => float(*number).unwrap_or(Value::Null),
        DataRef::String(text) => Value::String(text.clone()),
        DataRef::SharedString(text) => Value::String((*text).to_owned()),
        DataRef::Bool(flag) => Value::Bool(*flag),
        DataRef::DateTime(moment) if moment.is_datetime() => {
            let (year, month, day, hour, minute, second, _) = moment.to_ymd_hms_milli();
            Value::String(format!(
                "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"
            ))
        }
        DataRef::DateTime(duration) => float(duration.as_f64()).unwrap_or(Value::Null),
        DataRef::DateTimeIso(text) | DataRef::DurationIso(text) => Value::String(text.clone()),
        DataRef::Error(error) => Value::String(error.to_string()),
    }
}

/// A number as JSON: whole when it has no decimals, which is how Excel stores every number.
fn float(number: f64) -> Result<Value, String> {
    let value = Value::from(number);
    match whole(&value) {
        Some(whole) => Ok(Value::Number(whole.into())),
        None if value.is_null() => Err(format!("{number} is not a number the API takes")),
        None => Ok(value),
    }
}

/// An Avro value as a JSON value. A map keeps its keys, which `entry` reads as languages.
pub fn avro_cell(value: AvroValue) -> Result<Value, String> {
    Ok(match value {
        AvroValue::Null => Value::Null,
        AvroValue::Boolean(flag) => Value::Bool(flag),
        AvroValue::Int(number) => Value::Number(number.into()),
        AvroValue::Long(number) => Value::Number(number.into()),
        AvroValue::Float(number) => float(number.into())?,
        AvroValue::Double(number) => float(number)?,
        AvroValue::String(text) | AvroValue::Enum(_, text) => Value::String(text),
        AvroValue::Uuid(uuid) => Value::String(uuid.to_string()),
        AvroValue::Union(_, inner) => avro_cell(*inner)?,
        AvroValue::Array(items) => {
            Value::Array(items.into_iter().map(avro_cell).collect::<Result<_, _>>()?)
        }
        AvroValue::Map(items) => Value::Object(
            items
                .into_iter()
                .map(|(key, value)| avro_cell(value).map(|value| (key, value)))
                .collect::<Result<_, _>>()?,
        ),
        AvroValue::Date(days) => Value::String(date(days.into())),
        AvroValue::TimestampMillis(millis) => Value::String(timestamp(millis)),
        AvroValue::TimestampMicros(micros) => Value::String(timestamp(micros.div_euclid(1000))),
        AvroValue::TimestampNanos(nanos) => Value::String(timestamp(nanos.div_euclid(1_000_000))),
        other => {
            return Err(format!(
                "the Avro type of `{other:?}` is not supported; see `occtoo sources import --help`"
            ));
        }
    })
}

/// Milliseconds since 1970-01-01 UTC as an RFC 3339 timestamp.
fn timestamp(unix_millis: i64) -> String {
    let in_day = unix_millis.rem_euclid(DAY_MILLIS);
    let (hour, minute, second, millis) = (
        in_day / 3_600_000,
        in_day / 60_000 % 60,
        in_day / 1000 % 60,
        in_day % 1000,
    );
    let fraction = match millis {
        0 => String::new(),
        millis => format!(".{millis:03}"),
    };
    format!(
        "{}T{hour:02}:{minute:02}:{second:02}{fraction}Z",
        date(unix_millis.div_euclid(DAY_MILLIS))
    )
}

/// Days since 1970-01-01 as `YYYY-MM-DD`, by the "civil from days" algorithm of Howard Hinnant.
fn date(unix_days: i64) -> String {
    let shifted = unix_days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = match month_index {
        0..10 => month_index + 3,
        _ => month_index - 9,
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn property(id: &str, kind: Option<PropertyType>, delimiter: Option<&str>) -> SourceProperty {
        SourceProperty {
            id: id.to_owned(),
            display_name: id.to_owned(),
            description: None,
            kind,
            delimiter: delimiter.map(str::to_owned),
            state: "Active".to_owned(),
        }
    }

    fn header(names: &[&str]) -> Vec<Value> {
        names.iter().map(|name| json!(name)).collect()
    }

    #[test]
    fn format_is_told_from_the_extension() {
        assert_eq!(format(Path::new("a/Products.XLSX")), Some(Format::Xlsx));
        assert_eq!(format(Path::new("products.tsv")), Some(Format::Csv));
        assert_eq!(format(Path::new("products.avro")), Some(Format::Avro));
        assert_eq!(format(Path::new("products.json")), None);
    }

    #[test]
    fn delimiter_is_the_most_frequent_candidate() {
        assert_eq!(delimiter("id;name(en);tags"), b';');
        assert_eq!(delimiter("id\tname"), b'\t');
        assert_eq!(delimiter("id"), b',');
    }

    #[test]
    fn columns_header_with_language_is_split() {
        let columns = columns(&header(&["\u{feff}sku", "name(en)", "", "price"]), 0).unwrap();
        assert_eq!(
            columns,
            [
                Column {
                    index: 1,
                    property: "name".to_owned(),
                    language: Some("en".to_owned())
                },
                Column {
                    index: 3,
                    property: "price".to_owned(),
                    language: None
                },
            ]
        );
    }

    #[test]
    fn id_column_is_the_one_named_id_or_else_the_first() {
        assert_eq!(id_column(&header(&["name", " Id ", "sku"])), 1);
        assert_eq!(id_column(&header(&["sku", "name"])), 0);
    }

    #[test]
    fn entry_id_is_read_from_the_id_column() {
        let names = header(&["name", "id", "sku"]);
        let columns = columns(&names, 1).unwrap();
        let cells = [json!("Chair"), json!("entry-1"), json!("sku-1")];

        let entry = entry(&cells, 1, &columns, &BTreeMap::new()).unwrap();

        assert_eq!(entry.id, "entry-1");
        assert_eq!(entry.properties[1].id, "sku");
    }

    #[test]
    fn columns_bad_header_lists_every_problem() {
        let errors = columns(&header(&["", "1st", "name", "name"]), 0).unwrap_err();
        assert_eq!(errors.len(), 3, "{errors:?}");
    }

    #[test]
    fn entry_cells_are_read_as_the_type_of_their_property() {
        let columns = columns(
            &header(&[
                "id", "name(en)", "price", "stock", "active", "tags", "new", "empty",
            ]),
            0,
        )
        .unwrap();
        let known = [
            property("name", Some(PropertyType::LocalizedText), None),
            property("price", Some(PropertyType::Decimal), None),
            property("stock", Some(PropertyType::Integer), None),
            property("active", Some(PropertyType::Boolean), None),
            property("tags", Some(PropertyType::List), Some("|")),
            property("empty", Some(PropertyType::Text), None),
        ];
        let properties = known
            .iter()
            .map(|property| (property.id.clone(), property))
            .collect();
        let cells = [
            json!(" sku-1 "),
            json!("Chair"),
            json!("12.5"),
            json!(7.0),
            json!("TRUE"),
            json!("a| b"),
            json!("x"),
            json!(""),
        ];

        let entry = entry(&cells, 0, &columns, &properties).unwrap();

        assert_eq!(
            serde_json::to_value(&entry).unwrap(),
            json!({ "id": "sku-1", "properties": [
                { "id": "name", "value": "Chair", "language": "en" },
                { "id": "price", "value": 12.5 },
                { "id": "stock", "value": 7 },
                { "id": "active", "value": true },
                { "id": "tags", "value": ["a", "b"] },
                { "id": "new", "value": "x" },
                { "id": "empty", "value": null },
            ]})
        );
    }

    #[test]
    fn entry_bad_row_lists_every_problem() {
        let columns = columns(&header(&["id", "stock"]), 0).unwrap();
        let stock = property("stock", Some(PropertyType::Integer), None);
        let properties = BTreeMap::from([("stock".to_owned(), &stock)]);
        let cells = [json!("sku 1"), json!("many"), json!("stray")];

        let errors = entry(&cells, 0, &columns, &properties).unwrap_err();

        assert_eq!(errors.len(), 3, "{errors:?}");
        assert!(errors[2].contains("stock: `many` is not a whole number"));
        assert_eq!(
            entry(&[json!("")], 0, &columns, &properties).unwrap_err(),
            ["The entry id is missing."]
        );
    }

    #[test]
    fn entry_map_cell_gives_one_value_per_language() {
        let columns = columns(&header(&["id", "name"]), 0).unwrap();
        let cells = [json!("sku-1"), json!({ "en": "Chair", "sv": "Stol" })];

        let entry = entry(&cells, 0, &columns, &BTreeMap::new()).unwrap();

        assert_eq!(entry.properties.len(), 2);
        assert_eq!(entry.properties[1].language.as_deref(), Some("sv"));
    }

    #[test]
    fn entry_index_is_read_from_the_place() {
        assert_eq!(entry_index("entries[12].properties[0].value"), Some(12));
        assert_eq!(entry_index("entries"), None);
    }

    #[test]
    fn avro_cell_timestamp_is_rfc3339() {
        assert_eq!(
            avro_cell(AvroValue::TimestampMillis(1_795_183_115_250)).unwrap(),
            json!("2026-11-20T13:58:35.250Z")
        );
        assert_eq!(avro_cell(AvroValue::Date(-1)).unwrap(), json!("1969-12-31"));
        assert_eq!(
            avro_cell(AvroValue::TimestampMicros(951_782_400_000_000)).unwrap(),
            json!("2000-02-29T00:00:00Z")
        );
        assert!(avro_cell(AvroValue::Bytes(vec![1])).is_err());
    }
}
