use std::ffi::OsStr;
use std::fs;
use std::path::Path;

use chardetng::EncodingDetector;

const TEXT_EXTENSIONS: &[&str] = &[
    "txt",
    "md",
    "markdown",
    "rst",
    "adoc",
    "csv",
    "tsv",
    "json",
    "jsonl",
    "yaml",
    "yml",
    "toml",
    "xml",
    "html",
    "htm",
    "css",
    "scss",
    "less",
    "js",
    "mjs",
    "cjs",
    "ts",
    "tsx",
    "jsx",
    "rs",
    "py",
    "go",
    "java",
    "kt",
    "c",
    "cc",
    "cpp",
    "h",
    "hpp",
    "cs",
    "rb",
    "php",
    "swift",
    "sql",
    "sh",
    "bash",
    "zsh",
    "fish",
    "env",
    "ini",
    "cfg",
    "conf",
    "properties",
    "lock",
];

pub fn decode_text_file(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|err| format!("failed to read file: {err}"))?;
    if bytes.is_empty() {
        return Ok(String::new());
    }

    let extension = path
        .extension()
        .and_then(OsStr::to_str)
        .map(|value| value.to_ascii_lowercase());
    let trusted_extension = extension
        .as_deref()
        .is_some_and(|extension| TEXT_EXTENSIONS.contains(&extension));

    let mut detector = EncodingDetector::new();
    detector.feed(&bytes, true);
    let encoding = detector.guess(None, true);
    let (decoded, _, had_errors) = encoding.decode(&bytes);
    let text = decoded.into_owned();

    if !trusted_extension {
        if looks_binary(&bytes) {
            return Err("binary content".to_string());
        }
        if has_too_many_control_chars(&text) {
            return Err("decoded content looks binary".to_string());
        }
    }

    if had_errors && !trusted_extension {
        return Err("text decoding had replacement errors".to_string());
    }

    Ok(text)
}

fn looks_binary(bytes: &[u8]) -> bool {
    let sample = bytes.iter().take(8192);
    let mut control_count = 0usize;
    let mut total = 0usize;

    for byte in sample {
        total += 1;
        if *byte == 0 {
            return true;
        }
        let is_control = *byte < 0x09 || (*byte > 0x0d && *byte < 0x20);
        if is_control {
            control_count += 1;
        }
    }

    total > 0 && (control_count as f64 / total as f64) > 0.1
}

fn has_too_many_control_chars(text: &str) -> bool {
    let mut control = 0usize;
    let mut total = 0usize;

    for character in text.chars().take(8192) {
        total += 1;
        if character.is_control() && !matches!(character, '\n' | '\r' | '\t') {
            control += 1;
        }
    }

    total > 0 && (control as f64 / total as f64) > 0.05
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::tempdir;

    use super::*;

    #[test]
    fn binary_file_is_rejected() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("blob.bin");
        fs::write(&path, [0, 159, 146, 150]).unwrap();
        assert!(decode_text_file(&path).is_err());
    }

    #[test]
    fn utf8_text_file_is_accepted() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("note.txt");
        fs::write(&path, "hello, tokens").unwrap();
        assert_eq!(decode_text_file(&path).unwrap(), "hello, tokens");
    }
}
