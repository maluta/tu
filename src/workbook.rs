use std::path::Path;

use anyhow::Result;
use calamine::{Reader, open_workbook_auto};

pub fn extract_xlsx_text(path: &Path) -> Result<String> {
    let mut workbook = open_workbook_auto(path)?;
    let sheet_names = workbook.sheet_names().to_owned();
    let mut values = Vec::new();

    for sheet_name in sheet_names {
        if let Ok(range) = workbook.worksheet_range(&sheet_name) {
            for row in range.rows() {
                for cell in row {
                    let value = cell.to_string();
                    if !value.trim().is_empty() {
                        values.push(value);
                    }
                }
            }
        }
    }

    Ok(values.join("\n"))
}
