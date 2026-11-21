use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use apache_avro::types::Value as AvroValue;
use apache_avro::{Reader as AvroReader, Schema};
use calamine::{Reader as _, Xlsx, XlsxCellReader};
use serde_json::Value;

use crate::import::{self, Format, Row};

/// The format of a file of rows, told from its name.
pub fn format(path: &Path) -> Result<Format> {
    import::format(path).with_context(|| {
        format!(
            "`{}` is not a file of rows this command reads: it takes .csv, .tsv, .xlsx and .avro",
            path.display()
        )
    })
}

/// Every row of a file that fits in memory, the header row first, without the empty ones. A
/// file too large for that is read row by row with [`csv_rows`], [`XlsxRows`] or [`avro_rows`].
pub fn all_rows(path: &Path) -> Result<Vec<Row>> {
    let rows: Vec<Row> = match format(path)? {
        Format::Csv => csv_rows(path, None)?.collect::<Result<_>>(),
        Format::Xlsx => {
            let (mut workbook, sheet) = open_sheet(path)?;
            XlsxRows::new(&mut workbook, &sheet)?.0.collect()
        }
        Format::Avro => avro_rows(path)?.collect(),
    }
    .with_context(|| format!("could not read `{}`", path.display()))?;
    Ok(rows.into_iter().filter(|row| !blank(row)).collect())
}

/// Opens an Excel workbook and names its first worksheet.
pub fn open_sheet(path: &Path) -> Result<(Xlsx<BufReader<File>>, String)> {
    let workbook: Xlsx<BufReader<File>> = calamine::open_workbook(path)
        .with_context(|| format!("could not read `{}`", path.display()))?;
    let sheet = workbook
        .sheet_names()
        .into_iter()
        .next()
        .with_context(|| format!("`{}` has no worksheet", path.display()))?;
    Ok((workbook, sheet))
}

/// The rows of a worksheet, put together from its cells, which come row by row.
pub struct XlsxRows<'a> {
    cells: XlsxCellReader<'a, BufReader<File>>,
    /// The first cell of the next row: its row, its column and its value.
    ahead: Option<(u32, u32, Value)>,
    /// Whether the last cell was read. Asking the worksheet for more after that is an error.
    finished: bool,
}

impl<'a> XlsxRows<'a> {
    /// The rows of worksheet `sheet`, and the number of its last row.
    pub fn new(workbook: &'a mut Xlsx<BufReader<File>>, sheet: &str) -> Result<(Self, u64)> {
        let cells = workbook
            .worksheet_cells_reader(sheet)
            .with_context(|| format!("could not read worksheet `{sheet}`"))?;
        let last_row = u64::from(cells.dimensions().end.0) + 1;
        let rows = XlsxRows {
            cells,
            ahead: None,
            finished: false,
        };
        Ok((rows, last_row))
    }

    fn next_cell(&mut self) -> Result<Option<(u32, u32, Value)>> {
        if self.finished {
            return Ok(None);
        }
        let cell = self.cells.next_cell().context("could not read a cell")?;
        self.finished = cell.is_none();
        Ok(cell.map(|cell| {
            let (row, column) = cell.get_position();
            (row, column, import::excel_cell(cell.get_value()))
        }))
    }
}

impl Iterator for XlsxRows<'_> {
    type Item = Result<Row>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut cell = match self.ahead.take() {
            Some(cell) => Some(cell),
            None => match self.next_cell() {
                Ok(cell) => cell,
                Err(error) => return Some(Err(error)),
            },
        };
        let line = cell.as_ref()?.0;
        let mut cells: Vec<Value> = Vec::new();
        while let Some((row, column, value)) = cell.take() {
            if row != line {
                self.ahead = Some((row, column, value));
                break;
            }
            let column = column as usize;
            cells.resize(cells.len().max(column + 1), Value::Null);
            if let Some(slot) = cells.get_mut(column) {
                *slot = value;
            }
            cell = match self.next_cell() {
                Ok(cell) => cell,
                Err(error) => return Some(Err(error)),
            };
        }
        let number = u64::from(line) + 1;
        Some(Ok(Row {
            number,
            cells,
            done: number,
        }))
    }
}

/// The rows of a CSV file, read one at a time. A row's position is its line and how many bytes
/// of the file come before it.
pub fn csv_rows(
    path: &Path,
    delimiter: Option<char>,
) -> Result<impl Iterator<Item = Result<Row>> + use<>> {
    let unreadable = || format!("could not read `{}`", path.display());
    let delimiter = match delimiter {
        Some(delimiter) => {
            u8::try_from(delimiter).context("--delimiter takes one ASCII character")?
        }
        None => BufReader::new(File::open(path).with_context(unreadable)?)
            .lines()
            .next()
            .transpose()
            .with_context(unreadable)?
            .map_or(b',', |header| import::delimiter(&header)),
    };
    let records = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .trim(csv::Trim::All)
        .from_path(path)
        .with_context(unreadable)?
        .into_records();
    Ok(records.map(|record| {
        let record = record.context("the file is not valid CSV in UTF-8")?;
        let (number, done) = record
            .position()
            .map_or((0, 0), |position| (position.line(), position.byte()));
        Ok(Row {
            number,
            cells: record
                .iter()
                .map(|field| Value::String(field.to_owned()))
                .collect(),
            done,
        })
    }))
}

/// The rows of an Avro file: the names of its fields first, then one row per record.
pub fn avro_rows(path: &Path) -> Result<impl Iterator<Item = Result<Row>> + use<>> {
    let unreadable = || format!("could not read `{}`", path.display());
    let file = File::open(path).with_context(unreadable)?;
    let reader = AvroReader::new(BufReader::new(file)).with_context(unreadable)?;
    let Schema::Record(record) = reader.writer_schema() else {
        bail!("the Avro file has to hold records, one per entry");
    };
    let header = Row {
        number: 0,
        cells: record
            .fields
            .iter()
            .map(|field| Value::String(field.name.clone()))
            .collect(),
        done: 0,
    };
    let records = reader.zip(1u64..).map(|(record, number)| {
        let AvroValue::Record(fields) = record.context("the file is not valid Avro")? else {
            bail!("record {number} of the Avro file is not a record");
        };
        let cells = fields
            .into_iter()
            .map(|(name, value)| {
                import::avro_cell(value).map_err(|error| anyhow!("field `{name}`: {error}"))
            })
            .collect::<Result<Vec<Value>>>()?;
        Ok(Row {
            number,
            cells,
            done: number,
        })
    });
    Ok(std::iter::once(Ok(header)).chain(records))
}

/// Whether a row has no value in any cell.
pub fn blank(row: &Row) -> bool {
    row.cells.iter().all(|cell| import::text(cell).is_empty())
}
