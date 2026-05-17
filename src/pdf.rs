use std::path::Path;

use anyhow::{Context, Result};
use lopdf::Document;

/// Extract the text content of a PDF, one page after another in document
/// order. This mirrors `workbook::extract_xlsx_text`: a binary container is
/// opened and its embedded text is concatenated so it can be tokenized like
/// any other text. There is no OCR, so scanned/image-only PDFs yield little
/// or no text rather than an error.
pub fn extract_pdf_text(path: &Path) -> Result<String> {
    let doc = Document::load(path).context("failed to open PDF")?;
    let mut page_numbers: Vec<u32> = doc.get_pages().keys().copied().collect();
    page_numbers.sort_unstable();
    let text = doc
        .extract_text(&page_numbers)
        .context("failed to extract PDF text")?;
    Ok(text)
}

/// Test-only helper: write a minimal single-page PDF whose visible text is
/// `text`. Shared with crate-level scanner/aggregation tests.
#[cfg(test)]
pub(crate) fn write_text_pdf(path: &Path, text: &str) {
    use lopdf::content::{Content, Operation};
    use lopdf::{Document, Object, Stream, dictionary};

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });
    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! { "F1" => font_id },
    });
    let content = Content {
        operations: vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 48.into()]),
            Operation::new("Td", vec![100.into(), 600.into()]),
            Operation::new("Tj", vec![Object::string_literal(text)]),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "Contents" => content_id,
        "Resources" => resources_id,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn extracts_text_from_simple_pdf() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("sample.pdf");
        write_text_pdf(&path, "Hello PDF World");

        let text = extract_pdf_text(&path).unwrap();
        assert!(
            text.contains("Hello PDF World"),
            "extracted text was: {text:?}"
        );
    }

    #[test]
    fn missing_pdf_is_an_error() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("nope.pdf");
        assert!(extract_pdf_text(&path).is_err());
    }
}
