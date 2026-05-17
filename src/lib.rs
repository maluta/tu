pub mod cli;
pub mod gemini;
pub mod model;
pub mod output;
pub mod pdf;
pub mod scanner;
pub mod text;
pub mod workbook;

use std::path::PathBuf;

use anyhow::{Result, bail};
use serde::Serialize;

use crate::cli::Cli;
use crate::model::{ImageDetail, Model};
use crate::output::{render_human, render_json, render_skip_lines};
use crate::scanner::{EntryKind, GeminiMethod, Method, Report, SkipBackend, scan_targets};

#[derive(Debug, Clone)]
pub struct Config {
    pub targets: Vec<PathBuf>,
    pub summarize: bool,
    pub all: bool,
    pub max_depth: Option<usize>,
    pub human_readable: bool,
    pub json: bool,
    pub learn: bool,
    pub model: Model,
    pub gemini: bool,
    pub gemini_model: String,
    pub gemini_api_key: Option<String>,
    pub gemini_api_base: String,
    pub image_detail: ImageDetail,
    pub video_fps: f64,
    pub include_hidden: bool,
    pub follow_symlinks: bool,
    pub no_media: bool,
    pub verbose_skips: bool,
}

impl Config {
    pub fn from_cli(cli: Cli) -> Result<Self> {
        let targets = if cli.paths.is_empty() {
            vec![std::env::current_dir()?]
        } else {
            cli.paths
        };

        let gemini_api_key = std::env::var("GEMINI_API_KEY").ok();
        if cli.gemini && gemini_api_key.as_deref().is_none_or(str::is_empty) {
            bail!("--gemini requires GEMINI_API_KEY to be set");
        }

        Ok(Self {
            targets,
            summarize: cli.summarize,
            all: cli.all || cli.learn,
            max_depth: cli.max_depth,
            human_readable: cli.human_readable,
            json: cli.json,
            learn: cli.learn,
            model: cli.model,
            gemini: cli.gemini,
            gemini_model: cli.gemini_model,
            gemini_api_key,
            gemini_api_base: std::env::var("TU_GEMINI_API_BASE")
                .unwrap_or_else(|_| gemini::DEFAULT_API_BASE.to_string()),
            image_detail: cli.image_detail,
            video_fps: cli.video_fps,
            include_hidden: cli.include_hidden,
            follow_symlinks: cli.follow_symlinks,
            no_media: cli.no_media,
            verbose_skips: cli.verbose_skips,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct OutputEntry {
    pub path: String,
    pub kind: EntryKind,
    pub tokens: u64,
    pub display_tokens: String,
    pub file_count: u64,
    pub skipped_count: u64,
    pub estimation_method: Method,
    pub gemini_tokens: Option<u64>,
    pub gemini_display_tokens: Option<String>,
    pub gemini_skipped_count: u64,
    pub gemini_estimation_method: Option<GeminiMethod>,
    pub gemini_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OutputSummary {
    pub total_tokens: u64,
    pub total_files: u64,
    pub total_skipped: u64,
    pub gemini_total_tokens: Option<u64>,
    pub gemini_total_skipped: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct JsonReport {
    pub model: Model,
    pub gemini_enabled: bool,
    pub gemini_model: Option<String>,
    pub image_detail: ImageDetail,
    pub video_fps: f64,
    pub entries: Vec<OutputEntry>,
    pub skips: Vec<scanner::SkipRecord>,
    pub summary: OutputSummary,
}

pub fn execute(config: &Config) -> Result<Report> {
    scan_targets(config)
}

pub fn render(config: &Config, report: &Report) -> Result<String> {
    if config.json {
        let payload = JsonReport {
            model: config.model,
            gemini_enabled: config.gemini,
            gemini_model: config.gemini.then(|| config.gemini_model.clone()),
            image_detail: config.image_detail,
            video_fps: config.video_fps,
            entries: output_entries(config, report),
            skips: report.skips.clone(),
            summary: OutputSummary {
                total_tokens: report.total_tokens,
                total_files: report.total_files,
                total_skipped: report.total_skipped,
                gemini_total_tokens: report.gemini_total_tokens,
                gemini_total_skipped: report.gemini_total_skipped,
            },
        };
        render_json(&payload)
    } else {
        render_human(config, report)
    }
}

pub fn render_skips(config: &Config, report: &Report) -> Option<String> {
    if config.json || report.skips.is_empty() {
        return None;
    }

    let skips = report
        .skips
        .iter()
        .filter(|skip| match skip.backend {
            SkipBackend::Local => config.verbose_skips,
            SkipBackend::Gemini => config.gemini,
        })
        .cloned()
        .collect::<Vec<_>>();

    if skips.is_empty() {
        None
    } else {
        Some(render_skip_lines(&skips))
    }
}

pub fn output_entries(config: &Config, report: &Report) -> Vec<OutputEntry> {
    report
        .entries_for_output(config)
        .into_iter()
        .map(|node| OutputEntry {
            path: node.path.display().to_string(),
            kind: node.kind,
            tokens: node.tokens,
            display_tokens: if node.method == Method::Skipped {
                "-".to_string()
            } else {
                output::format_tokens(node.tokens, config.human_readable)
            },
            file_count: node.file_count,
            skipped_count: node.skipped_count,
            estimation_method: node.method,
            gemini_tokens: node.gemini_tokens,
            gemini_display_tokens: node
                .gemini_tokens
                .map(|tokens| output::format_tokens(tokens, config.human_readable)),
            gemini_skipped_count: node.gemini_skipped_count,
            gemini_estimation_method: node.gemini_method,
            gemini_error: node.gemini_error,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::tempdir;

    use super::*;

    fn test_config(targets: Vec<PathBuf>) -> Config {
        Config {
            targets,
            summarize: false,
            all: false,
            max_depth: None,
            human_readable: false,
            json: false,
            learn: false,
            model: Model::Gpt41,
            gemini: false,
            gemini_model: "gemini-2.0-flash".to_string(),
            gemini_api_key: None,
            gemini_api_base: gemini::DEFAULT_API_BASE.to_string(),
            image_detail: ImageDetail::High,
            video_fps: 1.0,
            include_hidden: false,
            follow_symlinks: false,
            no_media: false,
            verbose_skips: false,
        }
    }

    #[test]
    fn aggregates_nested_text_files() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let nested = root.join("nested");
        fs::create_dir_all(&nested).unwrap();
        fs::write(root.join("a.txt"), "hello world").unwrap();
        fs::write(nested.join("b.md"), "rust rust rust").unwrap();
        fs::write(root.join(".hidden.txt"), "should not count").unwrap();

        let config = test_config(vec![root.to_path_buf()]);
        let report = execute(&config).unwrap();

        assert_eq!(report.total_files, 2);
        assert_eq!(report.total_skipped, 0);
        assert!(report.total_tokens > 0);

        let entries = report.entries_for_output(&config);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries.last().unwrap().path, root);
    }

    #[test]
    fn counts_pdf_extracted_text() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        pdf::write_text_pdf(&root.join("doc.pdf"), "tokens from a pdf document");

        let mut config = test_config(vec![root.to_path_buf()]);
        config.all = true;
        let report = execute(&config).unwrap();

        assert_eq!(report.total_files, 1);
        assert_eq!(report.total_skipped, 0);
        assert!(report.total_tokens > 0);

        let entries = report.entries_for_output(&config);
        let pdf_entry = entries
            .iter()
            .find(|entry| entry.path.ends_with("doc.pdf"))
            .expect("pdf entry present");
        assert_eq!(pdf_entry.method, scanner::Method::PdfExtractedText);
    }

    #[test]
    fn direct_file_targets_render_without_all() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("notes.txt");
        fs::write(&path, "alpha beta gamma").unwrap();

        let config = test_config(vec![path.clone()]);
        let report = execute(&config).unwrap();
        let entries = report.entries_for_output(&config);

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, path);
        assert_eq!(entries[0].kind, EntryKind::File);
    }

    #[test]
    fn all_mode_includes_files() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("a.txt"), "alpha").unwrap();

        let mut config = test_config(vec![root.to_path_buf()]);
        config.all = true;
        let report = execute(&config).unwrap();
        let entries = report.entries_for_output(&config);

        assert_eq!(entries.len(), 2);
        assert!(entries.iter().any(|entry| entry.kind == EntryKind::File));
    }
}
