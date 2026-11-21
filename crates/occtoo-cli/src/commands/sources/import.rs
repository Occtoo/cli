use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use apache_avro::types::Value as AvroValue;
use apache_avro::{Reader as AvroReader, Schema};
use calamine::{Reader as _, Xlsx, XlsxCellReader};
use comfy_table::Table;
use occtoo::{Client, IngestReceipt, SourceEntry, SourceProperty};
use serde::Serialize;
use serde_json::Value;

use super::{BATCH, PROPERTY_LIMIT, type_name};
use crate::Endpoints;
use crate::commands::auth;
use crate::import::{self, Column, Format, Row};
use crate::input::confirmed;
use crate::output::{Output, print_json, table};

const SAMPLE_ROWS: usize = 3;
const SAMPLE_WIDTH: usize = 28;
const SEND_ATTEMPTS: u32 = 5;

/// What `import` prints at the end.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Imported<'a> {
    source_id: &'a str,
    rows: u64,
    accepted: u64,
    failed: u64,
    errors_file: Option<String>,
}

/// A row that was not imported: one line of the errors file.
#[derive(Serialize)]
struct RowError<'a> {
    row: u64,
    id: &'a str,
    errors: &'a [String],
}

/// What one import works with.
struct ImportJob<'a> {
    client: &'a Client,
    source_id: &'a str,
    path: &'a Path,
    properties: &'a [SourceProperty],
    yes: bool,
    output: Option<Output>,
}

/// The rows of a worksheet, put together from its cells, which come row by row.
struct XlsxRows<'a> {
    cells: XlsxCellReader<'a, BufReader<File>>,
    /// The first cell of the next row: its row, its column and its value.
    ahead: Option<(u32, u32, Value)>,
    /// Whether the last cell was read. Asking the worksheet for more after that is an error.
    finished: bool,
}

impl XlsxRows<'_> {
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

pub(super) async fn run(
    endpoints: &Endpoints,
    source_id: &str,
    path: &Path,
    delimiter: Option<char>,
    yes: bool,
    output: Option<Output>,
) -> Result<()> {
    let format = import::format(path).with_context(|| {
        format!(
            "`{}` is not a file this command reads: it takes .csv, .tsv, .xlsx and .avro",
            path.display()
        )
    })?;
    let unreadable = || format!("could not read `{}`", path.display());
    let client = auth::client(endpoints).await?;
    let properties = client
        .list_source_properties(source_id, PROPERTY_LIMIT)
        .await?;
    let job = ImportJob {
        client: &client,
        source_id,
        path,
        properties: &properties,
        yes,
        output,
    };
    match format {
        Format::Csv => {
            let size = std::fs::metadata(path).with_context(unreadable)?.len();
            let mut rows = csv_rows(path, delimiter).with_context(unreadable)?;
            import_rows(&job, &mut rows, Some(size)).await
        }
        Format::Xlsx => {
            let mut workbook: Xlsx<BufReader<File>> =
                calamine::open_workbook(path).with_context(unreadable)?;
            let sheet = workbook
                .sheet_names()
                .into_iter()
                .next()
                .with_context(|| format!("`{}` has no worksheet", path.display()))?;
            let cells = workbook
                .worksheet_cells_reader(&sheet)
                .with_context(unreadable)?;
            let last_row = u64::from(cells.dimensions().end.0) + 1;
            let mut rows = XlsxRows {
                cells,
                ahead: None,
                finished: false,
            };
            import_rows(&job, &mut rows, Some(last_row)).await
        }
        Format::Avro => {
            let file = File::open(path).with_context(unreadable)?;
            let reader = AvroReader::new(BufReader::new(file)).with_context(unreadable)?;
            let mut rows = avro_rows(reader)?;
            import_rows(&job, &mut rows, None).await
        }
    }
}

/// The rows of a CSV file, read one at a time. A row's position is its line and how many bytes
/// of the file come before it.
fn csv_rows(path: &Path, delimiter: Option<char>) -> Result<impl Iterator<Item = Result<Row>>> {
    let delimiter = match delimiter {
        Some(delimiter) => {
            u8::try_from(delimiter).context("--delimiter takes one ASCII character")?
        }
        None => BufReader::new(File::open(path)?)
            .lines()
            .next()
            .transpose()?
            .map_or(b',', |header| import::delimiter(&header)),
    };
    let records = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .trim(csv::Trim::All)
        .from_path(path)?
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
fn avro_rows<'a>(
    reader: AvroReader<'a, BufReader<File>>,
) -> Result<impl Iterator<Item = Result<Row>> + 'a> {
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

fn blank(row: &Row) -> bool {
    row.cells.iter().all(|cell| import::text(cell).is_empty())
}

/// Checks the header, shows a sample and asks, then sends the rows in batches as they are read.
/// `total` is where the last row is, in the unit of `Row::done`, when the reader knows it.
async fn import_rows(
    job: &ImportJob<'_>,
    rows: &mut dyn Iterator<Item = Result<Row>>,
    total: Option<u64>,
) -> Result<()> {
    let file = job.path.display();
    let unreadable = || format!("could not read `{file}`");
    let mut rows = rows.filter(|row| !row.as_ref().is_ok_and(blank));
    let header = rows
        .next()
        .transpose()
        .with_context(unreadable)?
        .with_context(|| format!("`{file}` is empty"))?;
    let id_column = import::id_column(&header.cells);
    let columns = import::columns(&header.cells, id_column).map_err(|errors| {
        anyhow!(
            "the header of `{file}` cannot be used, nothing was imported:\n  {}",
            errors.join("\n  ")
        )
    })?;
    if columns.is_empty() {
        bail!("`{file}` has no columns besides the entry id, so there is nothing to import");
    }
    let sample: Vec<Row> = rows
        .by_ref()
        .take(SAMPLE_ROWS)
        .collect::<Result<_>>()
        .with_context(unreadable)?;
    if sample.is_empty() {
        bail!("`{file}` has a header but no rows");
    }
    let properties: BTreeMap<String, &SourceProperty> = job
        .properties
        .iter()
        .map(|property| (property.id.to_lowercase(), property))
        .collect();
    eprintln!(
        "{}",
        preview(&header, id_column, &columns, &sample, &properties)
    );
    let question = format!("Import `{file}` into `{}`?", job.source_id);
    if !confirmed(&question, job.yes)? {
        eprintln!("Nothing was imported.");
        return Ok(());
    }

    let started = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let errors_path = std::env::temp_dir().join(format!(
        "occtoo-import-{}-{started}-{}.jsonl",
        job.source_id,
        std::process::id()
    ));
    let unwritable = || format!("could not write `{}`", errors_path.display());
    let mut report = BufWriter::new(File::create(&errors_path).with_context(unwritable)?);
    let progress = match total {
        Some(total) => cliclack::progress_bar(total),
        None => cliclack::spinner(),
    };
    progress.start(format!("Importing into {}", job.source_id));

    // ponytail: every entry id of the file is kept in memory to spot one that comes twice, some
    // 50 MB per million rows. Check within a batch only if files get too large for that.
    let mut seen: HashSet<String> = HashSet::new();
    let mut batch: Vec<(u64, SourceEntry)> = Vec::with_capacity(BATCH);
    let (mut read, mut accepted, mut failed) = (0u64, 0u64, 0u64);
    let mut stopped: Option<anyhow::Error> = None;
    // A row of `None` after the last one sends what is left in the batch.
    let ended = std::iter::once(None);
    for row in sample
        .into_iter()
        .map(Ok)
        .chain(rows)
        .map(Some)
        .chain(ended)
    {
        let done = match row {
            Some(Ok(row)) => {
                read += 1;
                let problems = match import::entry(&row.cells, id_column, &columns, &properties) {
                    Ok(entry) if seen.insert(entry.id.clone()) => {
                        batch.push((row.number, entry));
                        Vec::new()
                    }
                    Ok(_) => vec!["The entry id is used by an earlier row.".to_owned()],
                    Err(problems) => problems,
                };
                if !problems.is_empty() {
                    failed += 1;
                    let id = row
                        .cells
                        .get(id_column)
                        .map(import::text)
                        .unwrap_or_default();
                    record(&mut report, row.number, &id, &problems).with_context(unwritable)?;
                }
                Some(row.done)
            }
            Some(Err(error)) => {
                stopped = Some(error.context(format!("the rest of `{file}` could not be read")));
                None
            }
            None => None,
        };
        if batch.len() == BATCH || (done.is_none() && !batch.is_empty()) {
            match send(job.client, job.source_id, &batch, &mut report).await {
                Ok(refused) => {
                    accepted += batch.len() as u64 - refused;
                    failed += refused;
                    batch.clear();
                }
                Err(error) => {
                    stopped = Some(error);
                    break;
                }
            }
        }
        match (done, total) {
            (Some(done), Some(_)) => progress.set_position(done),
            (Some(_), None) => progress.set_message(format!(
                "Importing into {}: {read} rows read",
                job.source_id
            )),
            (None, _) => break,
        }
    }

    report.flush().with_context(unwritable)?;
    let errors_file = match failed {
        // Best effort: an empty errors file left behind in the temporary folder does no harm.
        0 => std::fs::remove_file(&errors_path).ok().and(None),
        _ => Some(errors_path.display().to_string()),
    };
    let summary = format!("{accepted} accepted, {failed} failed of {read} rows read");
    match &stopped {
        Some(_) => progress.error(format!("Import stopped: {summary}")),
        None => progress.stop(summary),
    }
    let imported = Imported {
        source_id: job.source_id,
        rows: read,
        accepted,
        failed,
        errors_file,
    };
    match job.output {
        Some(Output::Json) => print_json(&imported)?,
        _ => println!("{}", imported_table(&imported)),
    }
    if accepted > 0 {
        eprintln!("Occtoo accepted the entries and processes them in the background.");
    }
    match (stopped, &imported.errors_file) {
        (Some(error), _) => Err(error.context(format!(
            "the import stopped after {accepted} accepted rows; importing the file again \
             overwrites them with the same values"
        ))),
        (None, Some(errors_file)) => {
            bail!("{failed} row(s) were not imported; they are listed in {errors_file}")
        }
        (None, None) => Ok(()),
    }
}

/// Sends one batch and gives the number of rows the API refused. A request is accepted as a
/// whole or not at all, so the refused rows are written to the report and the others sent again.
async fn send(
    client: &Client,
    source_id: &str,
    batch: &[(u64, SourceEntry)],
    report: &mut BufWriter<File>,
) -> Result<u64> {
    let entries: Vec<SourceEntry> = batch.iter().map(|(_, entry)| entry.clone()).collect();
    let error = match send_patiently(client, source_id, &entries).await {
        Ok(_) => return Ok(0),
        Err(error) => error,
    };
    let refused: BTreeMap<usize, Vec<String>> = error
        .field_errors()
        .into_iter()
        .filter_map(|(place, messages)| Some((import::entry_index(&place)?, messages)))
        .fold(BTreeMap::new(), |mut refused, (index, messages)| {
            refused.entry(index).or_default().extend(messages);
            refused
        });
    if refused.is_empty() {
        return Err(error.into());
    }
    for (index, messages) in &refused {
        if let Some((row, entry)) = batch.get(*index) {
            record(report, *row, &entry.id, messages).context("could not write the errors file")?;
        }
    }
    let rest: Vec<&(u64, SourceEntry)> = batch
        .iter()
        .enumerate()
        .filter(|(index, _)| !refused.contains_key(index))
        .map(|(_, row)| row)
        .collect();
    let entries: Vec<SourceEntry> = rest.iter().map(|(_, entry)| entry.clone()).collect();
    if !entries.is_empty() {
        send_patiently(client, source_id, &entries).await?;
    }
    Ok(refused.len() as u64)
}

/// Sends entries, waiting and trying again while the API is busy or cannot be reached.
async fn send_patiently(
    client: &Client,
    source_id: &str,
    entries: &[SourceEntry],
) -> Result<IngestReceipt, occtoo::Error> {
    let mut attempt = 1;
    loop {
        match client.ingest_source_entries(source_id, entries).await {
            Err(error) if error.is_retryable() && attempt < SEND_ATTEMPTS => {
                tokio::time::sleep(Duration::from_secs(1 << attempt)).await;
                attempt += 1;
            }
            result => return result,
        }
    }
}

fn record(report: &mut BufWriter<File>, row: u64, id: &str, errors: &[String]) -> Result<()> {
    serde_json::to_writer(&mut *report, &RowError { row, id, errors })?;
    writeln!(report)?;
    Ok(())
}

/// What the file holds, for the person to check before it is imported: every column with the
/// type its values are read as and the values of the first rows.
fn preview(
    header: &Row,
    id_column: usize,
    columns: &[Column],
    sample: &[Row],
    properties: &BTreeMap<String, &SourceProperty>,
) -> Table {
    let shown = |row: &Row, index: usize| {
        let text = row.cells.get(index).map(import::text).unwrap_or_default();
        console::truncate_str(&text, SAMPLE_WIDTH, "…").into_owned()
    };
    let line = |index: usize, reads_as: String| {
        [shown(header, index), reads_as]
            .into_iter()
            .chain(sample.iter().map(|row| shown(row, index)))
            .collect::<Vec<String>>()
    };
    let titles: Vec<String> = ["Column".to_owned(), "Read as".to_owned()]
        .into_iter()
        .chain(sample.iter().map(|row| format!("Row {}", row.number)))
        .collect();
    let mut table = table(&titles.iter().map(String::as_str).collect::<Vec<_>>());
    table.add_row(line(id_column, "entry id".to_owned()));
    table.add_rows(columns.iter().map(|column| {
        let reads_as = match properties.get(&column.property.to_lowercase()) {
            Some(property) if property.kind.is_some() => type_name(property),
            Some(_) => "no type yet".to_owned(),
            None => "new property".to_owned(),
        };
        line(column.index, reads_as)
    }));
    table
}

fn imported_table(imported: &Imported) -> Table {
    let mut table = table(&["Source", "Rows", "Accepted", "Failed"]);
    table.add_row(vec![
        imported.source_id.to_owned(),
        imported.rows.to_string(),
        imported.accepted.to_string(),
        imported.failed.to_string(),
    ]);
    table
}
