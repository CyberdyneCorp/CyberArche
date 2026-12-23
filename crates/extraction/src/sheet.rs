//! CSV and Excel rows as text. Rows without any value are left out.

use crate::{text, unreadable};
use calamine::{DataRef, ExcelDateTime, Reader, SheetType, Xlsx};
use chrono::{Duration, NaiveDateTime, Timelike};
use cyberarche_application::{AppError, AppResult};
use cyberarche_domain::pydatetime::format_timedelta;
use cyberarche_domain::pyvalue::float_repr;
use std::collections::BTreeMap;
use std::io::Cursor;

type Rows = Vec<Vec<String>>;
type Workbook<'a> = Xlsx<Cursor<&'a [u8]>>;

/// A sheet is as wide as its last used column, so two far apart cells could
/// otherwise ask for billions.
const MAX_CELLS: usize = 5_000_000;
/// Above this, floats no longer hold every whole number.
const MAX_WHOLE: f64 = 1e16;

pub fn csv_rows(content: &[u8]) -> AppResult<Rows> {
    let text = text(content);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    let rows = reader.records().map(|record| {
        let record = record.map_err(|_| unreadable("CSV file"))?;
        Ok(record.iter().map(str::to_owned).collect())
    });
    rows.collect()
}

pub fn first_sheet(content: &[u8]) -> AppResult<Rows> {
    let mut workbook = open(content)?;
    match sheet_names(&workbook).first() {
        Some(name) => rows(&mut workbook, name),
        None => Ok(Rows::new()),
    }
}

/// Every sheet with its name.
pub fn sheets(content: &[u8]) -> AppResult<Vec<(String, Rows)>> {
    let mut workbook = open(content)?;
    let names = sheet_names(&workbook).into_iter();
    names
        .map(|name| rows(&mut workbook, &name).map(|rows| (name, rows)))
        .collect()
}

fn open(content: &[u8]) -> AppResult<Workbook<'_>> {
    Xlsx::new(Cursor::new(content)).map_err(|error| {
        tracing::debug!(%error, "unreadable Excel workbook");
        unreadable("Excel workbook")
    })
}

fn sheet_names(workbook: &Workbook<'_>) -> Vec<String> {
    let sheets = workbook.sheets_metadata().iter();
    sheets
        .filter(|sheet| sheet.typ == SheetType::WorkSheet)
        .map(|sheet| sheet.name.clone())
        .collect()
}

fn rows(workbook: &mut Workbook<'_>, name: &str) -> AppResult<Rows> {
    let failed = |_| unreadable(&format!("sheet {name}"));
    let mut cells = workbook.worksheet_cells_reader(name).map_err(failed)?;
    let mut rows: BTreeMap<u32, Vec<(usize, String)>> = BTreeMap::new();
    let mut width = 0;
    while let Some(cell) = cells.next_cell().map_err(failed)? {
        if let Some(text) = cell_text(cell.get_value()) {
            let (row, column) = cell.get_position();
            let column = column as usize;
            width = width.max(column + 1);
            rows.entry(row).or_default().push((column, text));
        }
    }
    if rows.len().saturating_mul(width) > MAX_CELLS {
        return Err(AppError::validation(&format!("sheet {name} is too large")));
    }
    Ok(rows.into_values().map(|row| filled(row, width)).collect())
}

fn filled(cells: Vec<(usize, String)>, width: usize) -> Vec<String> {
    let mut row = vec![String::new(); width];
    for (column, text) in cells {
        row[column] = text;
    }
    row
}

/// The value as Python would print it; `None` for an empty cell.
fn cell_text(value: &DataRef<'_>) -> Option<String> {
    Some(match value {
        DataRef::Empty => return None,
        DataRef::Int(number) => number.to_string(),
        DataRef::Float(number) => number_text(*number),
        DataRef::String(text) => text.clone(),
        DataRef::SharedString(text) => (*text).to_owned(),
        DataRef::Bool(true) => "True".to_owned(),
        DataRef::Bool(false) => "False".to_owned(),
        DataRef::DateTime(moment) => moment_text(moment),
        DataRef::DateTimeIso(text) => text.trim_end_matches('Z').replacen('T', " ", 1),
        DataRef::DurationIso(text) => text.clone(),
        DataRef::Error(error) => error.to_string(),
    })
}

fn number_text(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < MAX_WHOLE {
        format!("{number:.0}")
    } else {
        float_repr(number)
    }
}

fn moment_text(moment: &ExcelDateTime) -> String {
    let days = moment.as_f64();
    if moment.is_duration() {
        let micros = moment
            .as_duration()
            .and_then(|d| Duration::num_microseconds(&d));
        return micros.map_or_else(|| "#VALUE!".to_owned(), format_timedelta);
    }
    match moment.as_datetime() {
        // A bare time of day is stored as a fraction of day zero.
        Some(time) if (0.0..1.0).contains(&days) => with_fraction(time, "%H:%M:%S"),
        Some(time) => with_fraction(time, "%Y-%m-%d %H:%M:%S"),
        None => "#VALUE!".to_owned(),
    }
}

fn with_fraction(time: NaiveDateTime, format: &str) -> String {
    let text = time.format(format).to_string();
    match time.nanosecond() / 1_000 {
        0 => text,
        micros => format!("{text}.{micros:06}"),
    }
}
