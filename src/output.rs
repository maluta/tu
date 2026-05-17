use std::io::IsTerminal;

use anyhow::Result;

use crate::model::{ImageDetail, Model};
use crate::scanner::{EntryKind, Method, Report, SkipBackend, SkipRecord};
use crate::{Config, OutputEntry, output_entries};

pub fn render_human(config: &Config, report: &Report) -> Result<String> {
    let entries = output_entries(config, report);

    if config.learn {
        if entries.is_empty() {
            return Ok(String::new());
        }
        return Ok(render_learn(config, &entries));
    }

    if entries.is_empty() {
        return Ok(String::new());
    }

    if std::io::stdout().is_terminal() {
        Ok(render_columns(config, &entries))
    } else {
        Ok(render_tab(config, &entries))
    }
}

pub fn render_json(report: &crate::JsonReport) -> Result<String> {
    Ok(format!("{}\n", serde_json::to_string_pretty(report)?))
}

pub fn render_skip_lines(skips: &[SkipRecord]) -> String {
    let mut lines = skips
        .iter()
        .map(|skip| {
            format!(
                "skip\t{}\t{}\t{}\t{}",
                backend_name(skip.backend),
                skip.reason,
                skip.detected_type,
                skip.path
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    if !lines.is_empty() {
        lines.push('\n');
    }
    lines
}

pub fn format_tokens(tokens: u64, human_readable: bool) -> String {
    if !human_readable {
        return tokens.to_string();
    }

    const UNITS: [&str; 5] = ["", "K", "M", "B", "T"];
    let mut value = tokens as f64;
    let mut index = 0usize;

    while value >= 1000.0 && index + 1 < UNITS.len() {
        value /= 1000.0;
        index += 1;
    }

    if index == 0 {
        format!("{tokens}")
    } else {
        format!("{value:.1}{}", UNITS[index])
    }
}

fn render_tab(config: &Config, entries: &[OutputEntry]) -> String {
    let mut lines = Vec::with_capacity(entries.len());
    for entry in entries {
        if config.gemini {
            lines.push(format!(
                "{}\t{}\t{}",
                entry.display_tokens,
                entry.gemini_display_tokens.as_deref().unwrap_or("-"),
                entry.path
            ));
        } else {
            lines.push(format!("{}\t{}", entry.display_tokens, entry.path));
        }
    }
    let mut rendered = lines.join("\n");
    if !rendered.is_empty() {
        rendered.push('\n');
    }
    rendered
}

fn render_columns(config: &Config, entries: &[OutputEntry]) -> String {
    let mut out = String::new();
    out.push_str(&assumptions_line(config));
    out.push('\n');
    out.push_str(&render_table(config, entries, false));
    out
}

fn render_learn(config: &Config, entries: &[OutputEntry]) -> String {
    let mut out = String::new();
    out.push_str(&learn_primer(config));
    out.push('\n');
    out.push_str(&render_table(config, entries, true));
    out.push('\n');
    out.push_str(&learn_tips(config));
    out
}

fn render_table(config: &Config, entries: &[OutputEntry], annotate: bool) -> String {
    let mut out = String::new();
    if entries.is_empty() {
        return out;
    }

    let mut nums: Vec<String> = Vec::with_capacity(entries.len());
    let mut brackets: Vec<String> = Vec::with_capacity(entries.len());
    let mut geminis: Vec<Option<String>> = Vec::with_capacity(entries.len());
    let mut kinds: Vec<String> = Vec::with_capacity(entries.len());

    for entry in entries {
        let skipped = entry.estimation_method == Method::Skipped;
        nums.push(format_count(entry.tokens, skipped, config.human_readable));
        brackets.push(format!("[{}]", method_tag(entry.estimation_method)));
        if config.gemini {
            geminis.push(Some(match entry.gemini_tokens {
                Some(value) => format_count(value, false, config.human_readable),
                None => "-".to_string(),
            }));
        } else {
            geminis.push(None);
        }
        kinds.push(kind_tag(entry.kind).to_string());
    }

    let num_w = nums.iter().map(|s| s.chars().count()).max().unwrap_or(0);
    let bracket_w = brackets
        .iter()
        .map(|s| s.chars().count())
        .max()
        .unwrap_or(0);
    let tokens_w = (num_w + 1 + bracket_w).max("TOKENS".chars().count());
    let gemini_w = if config.gemini {
        geminis
            .iter()
            .filter_map(|g| g.as_deref())
            .map(|s| s.chars().count())
            .max()
            .unwrap_or(0)
            .max("GEMINI".chars().count())
    } else {
        0
    };
    let kind_w = kinds
        .iter()
        .map(|s| s.chars().count())
        .max()
        .unwrap_or(0)
        .max("KIND".chars().count());

    out.push_str(&pad_left_align("TOKENS", tokens_w));
    if config.gemini {
        out.push_str("  ");
        out.push_str(&pad_right_align("GEMINI", gemini_w));
    }
    out.push_str("  ");
    out.push_str(&pad_left_align("KIND", kind_w));
    out.push_str("  PATH\n");

    for (i, entry) in entries.iter().enumerate() {
        let tokens_cell = format!(
            "{} {}",
            pad_right_align(&nums[i], num_w),
            pad_left_align(&brackets[i], bracket_w),
        );
        out.push_str(&pad_left_align(&tokens_cell, tokens_w));
        if let Some(g) = &geminis[i] {
            out.push_str("  ");
            out.push_str(&pad_right_align(g, gemini_w));
        }
        out.push_str("  ");
        out.push_str(&pad_left_align(&kinds[i], kind_w));
        out.push_str("  ");
        out.push_str(&entry.path);
        out.push('\n');

        if annotate {
            out.push_str("    \u{2937} ");
            out.push_str(learn_explanation(
                entry.estimation_method,
                config.model,
                config.image_detail,
            ));
            out.push('\n');
        }
    }

    out
}

fn assumptions_line(config: &Config) -> String {
    let mut parts = vec![
        format!("model: {}", model_name(config.model)),
        format!("image-detail: {}", image_detail_name(config.image_detail)),
    ];
    if config.gemini {
        parts.push(format!("gemini: {}", config.gemini_model));
    }
    parts.join("   ")
}

fn learn_primer(config: &Config) -> String {
    let mut out = String::new();
    out.push_str("Tokens depend on the tokenizer and model. tu is counting with:\n");
    out.push_str(&format!(
        "  - model: {} ({})\n",
        model_name(config.model),
        match config.model {
            Model::Gpt41 => "OpenAI o200k_base for text; tile rules for images",
            Model::Gpt41Mini => "OpenAI o200k_base for text; mini patch rules for images",
            Model::Gpt41Nano => "OpenAI o200k_base for text; nano patch rules for images",
        }
    ));
    out.push_str(&format!(
        "  - image-detail: {} ({})\n",
        image_detail_name(config.image_detail),
        match (config.model, config.image_detail) {
            (Model::Gpt41, ImageDetail::High) =>
                "scale to 768px shortest edge, then 85 + 170 per 512x512 tile",
            (Model::Gpt41, ImageDetail::Low) => "flat 85 tokens per image",
            (Model::Gpt41Mini, _) => "32x32 patches up to 1536, x1.62 (mini)",
            (Model::Gpt41Nano, _) => "32x32 patches up to 1536, x2.46 (nano)",
        }
    ));
    if config.gemini {
        out.push_str(&format!(
            "  - gemini: {} (remote countTokens API; Google's tokenizer)\n",
            config.gemini_model
        ));
    }
    out
}

fn learn_explanation(method: Method, model: Model, detail: ImageDetail) -> &'static str {
    match method {
        Method::TextO200kBase => {
            "encoded with OpenAI's o200k_base tokenizer; ~4 chars/token typical for English prose."
        }
        Method::XlsxExtractedText => {
            "extracted cell text from the workbook; charts, embedded media, and formulas are not counted."
        }
        Method::PdfExtractedText => {
            "extracted page text from the PDF (no OCR); scanned or image-only pages contribute little or no text."
        }
        Method::ImageEstimate => match (model, detail) {
            (Model::Gpt41, ImageDetail::High) => {
                "scaled to fit a 768px shortest edge, then split into 512x512 tiles; 85 + 170xN tiles."
            }
            (Model::Gpt41, ImageDetail::Low) => {
                "flat 85 tokens (low detail); image dimensions are ignored."
            }
            (Model::Gpt41Mini, _) => {
                "split into 32x32 patches, capped at 1536; patch count x 1.62 (mini)."
            }
            (Model::Gpt41Nano, _) => {
                "split into 32x32 patches, capped at 1536; patch count x 2.46 (nano)."
            }
        },
        Method::VideoFrameProxy => {
            "GPT-4.1 has no native video input; tu samples frames via ffprobe and charges each as an image (proxy estimate)."
        }
        Method::Mixed => {
            "directory aggregate; child files used different estimation methods (text, image, etc.)."
        }
        Method::Skipped => "not counted (binary content, symlink, or unsupported file type).",
    }
}

fn learn_tips(config: &Config) -> String {
    let mut out = String::new();
    out.push_str("Try:\n");
    if matches!(config.image_detail, ImageDetail::High) {
        out.push_str("  --image-detail low     flat 85 tokens per image, ignores dimensions\n");
    }
    if !config.gemini {
        out.push_str("  --gemini               also query Google's countTokens for comparison\n");
    }
    if matches!(config.model, Model::Gpt41) {
        out.push_str("  --model gpt-4.1-mini   patch-based image rules (32x32 patches x 1.62)\n");
    }
    out.push_str("  --json                 machine-readable output for scripts\n");
    out
}

fn model_name(model: Model) -> &'static str {
    match model {
        Model::Gpt41 => "gpt-4.1",
        Model::Gpt41Mini => "gpt-4.1-mini",
        Model::Gpt41Nano => "gpt-4.1-nano",
    }
}

fn image_detail_name(detail: ImageDetail) -> &'static str {
    match detail {
        ImageDetail::High => "high",
        ImageDetail::Low => "low",
    }
}

fn pad_right_align(cell: &str, width: usize) -> String {
    let cell_width = cell.chars().count();
    if cell_width >= width {
        cell.to_string()
    } else {
        format!("{}{}", " ".repeat(width - cell_width), cell)
    }
}

fn pad_left_align(cell: &str, width: usize) -> String {
    let cell_width = cell.chars().count();
    if cell_width >= width {
        cell.to_string()
    } else {
        format!("{}{}", cell, " ".repeat(width - cell_width))
    }
}

fn format_count(tokens: u64, skipped: bool, human_readable: bool) -> String {
    if skipped {
        return "-".to_string();
    }
    if human_readable {
        format_tokens(tokens, true)
    } else {
        format_with_commas(tokens)
    }
}

fn format_with_commas(n: u64) -> String {
    let raw = n.to_string();
    let chars: Vec<char> = raw.chars().collect();
    let total = chars.len();
    let mut out = String::with_capacity(total + total / 3);
    for (i, ch) in chars.iter().enumerate() {
        if i > 0 && (total - i) % 3 == 0 {
            out.push(',');
        }
        out.push(*ch);
    }
    out
}

fn kind_tag(kind: EntryKind) -> &'static str {
    match kind {
        EntryKind::Directory => "dir",
        EntryKind::File => "file",
    }
}

fn method_tag(method: Method) -> &'static str {
    match method {
        Method::TextO200kBase => "text",
        Method::XlsxExtractedText => "xlsx",
        Method::PdfExtractedText => "pdf",
        Method::ImageEstimate => "img",
        Method::VideoFrameProxy => "vid~",
        Method::Mixed => "mix",
        Method::Skipped => "skip",
    }
}

fn backend_name(backend: SkipBackend) -> &'static str {
    match backend {
        SkipBackend::Local => "local",
        SkipBackend::Gemini => "gemini",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::GeminiMethod;

    fn entry(
        path: &str,
        tokens: u64,
        kind: EntryKind,
        method: Method,
        gemini: Option<u64>,
    ) -> OutputEntry {
        OutputEntry {
            path: path.to_string(),
            kind,
            tokens,
            display_tokens: format_with_commas(tokens),
            file_count: 1,
            skipped_count: 0,
            estimation_method: method,
            gemini_tokens: gemini,
            gemini_display_tokens: gemini.map(format_with_commas),
            gemini_skipped_count: 0,
            gemini_estimation_method: gemini.map(|_| GeminiMethod::ApiText),
            gemini_error: None,
        }
    }

    #[test]
    fn commas_split_thousands() {
        assert_eq!(format_with_commas(0), "0");
        assert_eq!(format_with_commas(42), "42");
        assert_eq!(format_with_commas(1_000), "1,000");
        assert_eq!(format_with_commas(14_249), "14,249");
        assert_eq!(format_with_commas(1_000_000), "1,000,000");
    }

    #[test]
    fn skipped_count_renders_as_dash() {
        assert_eq!(format_count(0, true, false), "-");
        assert_eq!(format_count(123, false, false), "123");
        assert_eq!(format_count(2_500, false, true), "2.5K");
    }

    #[test]
    fn columns_layout_inlines_method_in_tokens() {
        let entries = vec![
            entry("src/", 14_249, EntryKind::Directory, Method::Mixed, None),
            entry(
                "logo.png",
                765,
                EntryKind::File,
                Method::ImageEstimate,
                None,
            ),
        ];
        let config = test_config(false);
        let rendered = render_columns(&config, &entries);
        let mut lines = rendered.lines();
        let _assumptions = lines.next().unwrap();
        let header = lines.next().unwrap();
        assert!(header.starts_with("TOKENS"));
        assert!(!header.contains("METHOD"));
        assert!(header.contains("KIND"));
        assert!(header.ends_with("PATH"));
        let row_one = lines.next().unwrap();
        assert!(row_one.contains("14,249 [mix]"));
        assert!(row_one.contains("dir"));
        assert!(row_one.ends_with("src/"));
        let row_two = lines.next().unwrap();
        assert!(row_two.contains("765 [img]"));
        assert!(row_two.ends_with("logo.png"));
    }

    #[test]
    fn columns_skipped_row_shows_dash_with_skip_tag() {
        let entries = vec![entry(
            "weird.bin",
            0,
            EntryKind::File,
            Method::Skipped,
            None,
        )];
        let config = test_config(false);
        let rendered = render_columns(&config, &entries);
        assert!(rendered.contains("- [skip]"));
    }

    #[test]
    fn columns_have_assumptions_header_without_gemini() {
        let entries = vec![entry(
            "README.md",
            915,
            EntryKind::File,
            Method::TextO200kBase,
            None,
        )];
        let config = test_config(false);
        let rendered = render_columns(&config, &entries);
        let first = rendered.lines().next().unwrap();
        assert!(first.contains("model: gpt-4.1"));
        assert!(first.contains("image-detail: high"));
        assert!(!first.contains("gemini:"));
    }

    #[test]
    fn columns_assumptions_header_includes_gemini_model() {
        let entries = vec![entry(
            "README.md",
            915,
            EntryKind::File,
            Method::TextO200kBase,
            Some(920),
        )];
        let config = test_config(true);
        let rendered = render_columns(&config, &entries);
        let first = rendered.lines().next().unwrap();
        assert!(first.contains("gemini: gemini-2.0-flash"));
    }

    #[test]
    fn tab_renderer_has_no_assumptions_header() {
        let entries = vec![entry(
            "README.md",
            915,
            EntryKind::File,
            Method::TextO200kBase,
            None,
        )];
        let config = test_config(false);
        let rendered = render_tab(&config, &entries);
        assert!(!rendered.contains("model:"));
        assert!(!rendered.contains("image-detail:"));
        assert!(!rendered.contains("[text]"));
        assert_eq!(rendered, "915\tREADME.md\n");
    }

    #[test]
    fn gemini_mode_adds_gemini_column() {
        let entries = vec![entry(
            "notes.md",
            120,
            EntryKind::File,
            Method::TextO200kBase,
            Some(112),
        )];
        let config = test_config(true);
        let rendered = render_columns(&config, &entries);
        let table_header = rendered.lines().nth(1).unwrap();
        assert!(table_header.contains("GEMINI"));
        assert!(rendered.contains("112"));
        assert!(rendered.contains("[text]"));
    }

    #[test]
    fn learn_mode_emits_primer_annotations_and_tips() {
        let entries = vec![
            entry(
                "README.md",
                887,
                EntryKind::File,
                Method::TextO200kBase,
                None,
            ),
            entry(
                "logo.png",
                765,
                EntryKind::File,
                Method::ImageEstimate,
                None,
            ),
        ];
        let config = test_config_learn();
        let rendered = render_learn(&config, &entries);
        assert!(rendered.starts_with("Tokens depend on"));
        assert!(rendered.contains("model: gpt-4.1"));
        assert!(rendered.contains("\u{2937} encoded with OpenAI's o200k_base"));
        assert!(rendered.contains("\u{2937} scaled to fit a 768px shortest edge"));
        assert!(rendered.contains("Try:"));
        assert!(rendered.contains("--image-detail low"));
        assert!(rendered.contains("--gemini "));
        assert!(rendered.contains("--json"));
    }

    #[test]
    fn learn_tips_omit_already_enabled_flags() {
        let entries = vec![entry(
            "notes.md",
            10,
            EntryKind::File,
            Method::TextO200kBase,
            Some(11),
        )];
        let mut config = test_config_learn();
        config.gemini = true;
        config.image_detail = ImageDetail::Low;
        config.model = Model::Gpt41Mini;
        let rendered = render_learn(&config, &entries);
        assert!(rendered.contains("Try:"));
        assert!(!rendered.contains("--image-detail low"));
        assert!(!rendered.contains("--gemini "));
        assert!(!rendered.contains("--model gpt-4.1-mini"));
        assert!(rendered.contains("--json"));
    }

    #[test]
    fn learn_explanation_varies_by_image_detail() {
        let high = learn_explanation(Method::ImageEstimate, Model::Gpt41, ImageDetail::High);
        let low = learn_explanation(Method::ImageEstimate, Model::Gpt41, ImageDetail::Low);
        assert!(high.contains("tiles"));
        assert!(low.contains("85"));
        assert_ne!(high, low);
    }

    #[test]
    fn cli_rejects_learn_with_json() {
        use clap::Parser;
        let result = crate::cli::Cli::try_parse_from(["tu", "--learn", "--json", "README.md"]);
        assert!(result.is_err());
    }

    fn test_config(gemini: bool) -> Config {
        Config {
            targets: vec![],
            summarize: false,
            all: false,
            max_depth: None,
            human_readable: false,
            json: false,
            learn: false,
            model: crate::model::Model::Gpt41,
            gemini,
            gemini_model: "gemini-2.0-flash".to_string(),
            gemini_api_key: None,
            gemini_api_base: crate::gemini::DEFAULT_API_BASE.to_string(),
            image_detail: crate::model::ImageDetail::High,
            video_fps: 1.0,
            include_hidden: false,
            follow_symlinks: false,
            no_media: false,
            verbose_skips: false,
        }
    }

    fn test_config_learn() -> Config {
        let mut config = test_config(false);
        config.learn = true;
        config
    }
}
