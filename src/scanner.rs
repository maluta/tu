use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use tiktoken_rs::{CoreBPE, o200k_base};

use crate::Config;
use crate::gemini::GeminiClient;
use crate::pdf::extract_pdf_text;
use crate::text::decode_text_file;
use crate::workbook::extract_xlsx_text;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    File,
    Directory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    TextO200kBase,
    XlsxExtractedText,
    PdfExtractedText,
    ImageEstimate,
    VideoFrameProxy,
    Mixed,
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GeminiMethod {
    ApiText,
    ApiXlsxExtractedText,
    ApiInlinePdf,
    ApiInlineImage,
    ApiUploadedVideo,
    Mixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipBackend {
    Local,
    Gemini,
}

#[derive(Debug, Clone, Serialize)]
pub struct SkipRecord {
    pub backend: SkipBackend,
    pub path: String,
    pub reason: String,
    pub detected_type: String,
}

#[derive(Debug, Clone)]
pub struct Node {
    pub path: PathBuf,
    pub kind: EntryKind,
    pub tokens: u64,
    pub file_count: u64,
    pub skipped_count: u64,
    pub method: Method,
    pub gemini_tokens: Option<u64>,
    pub gemini_skipped_count: u64,
    pub gemini_method: Option<GeminiMethod>,
    pub gemini_error: Option<String>,
    pub depth: usize,
    pub children: Vec<Node>,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub roots: Vec<Node>,
    pub skips: Vec<SkipRecord>,
    pub total_tokens: u64,
    pub total_files: u64,
    pub total_skipped: u64,
    pub gemini_total_tokens: Option<u64>,
    pub gemini_total_skipped: u64,
}

impl Report {
    pub fn entries_for_output(&self, config: &Config) -> Vec<Node> {
        let mut entries = Vec::new();
        for root in &self.roots {
            if config.summarize {
                entries.push(strip_children(root));
            } else {
                collect_entries(root, config, &mut entries);
            }
        }
        entries
    }
}

#[derive(Debug, Clone, Copy)]
struct LocalCount {
    tokens: u64,
    file_count: u64,
    skipped_count: u64,
    method: Method,
}

impl LocalCount {
    fn counted(tokens: u64, method: Method) -> Self {
        Self {
            tokens,
            file_count: 1,
            skipped_count: 0,
            method,
        }
    }

    fn skipped() -> Self {
        Self {
            tokens: 0,
            file_count: 0,
            skipped_count: 1,
            method: Method::Skipped,
        }
    }

    fn hidden_omission() -> Self {
        Self {
            tokens: 0,
            file_count: 0,
            skipped_count: 0,
            method: Method::Skipped,
        }
    }
}

#[derive(Default)]
struct GeminiCount {
    tokens: Option<u64>,
    skipped_count: u64,
    method: Option<GeminiMethod>,
    error: Option<String>,
}

struct ScanContext {
    config: Config,
    tokenizer: CoreBPE,
    gemini: Option<GeminiClient>,
}

pub fn scan_targets(config: &Config) -> Result<Report> {
    if config.video_fps <= 0.0 {
        return Err(anyhow!("--video-fps must be greater than 0"));
    }

    let tokenizer = match config.model.tokenizer_name() {
        "o200k_base" => o200k_base().context("failed to initialize o200k_base tokenizer")?,
        other => return Err(anyhow!("unsupported tokenizer mapping: {other}")),
    };

    let gemini = if config.gemini {
        Some(GeminiClient::new(
            config
                .gemini_api_key
                .clone()
                .ok_or_else(|| anyhow!("missing GEMINI_API_KEY"))?,
            config.gemini_api_base.clone(),
        )?)
    } else {
        None
    };

    let context = ScanContext {
        config: config.clone(),
        tokenizer,
        gemini,
    };

    let mut roots = Vec::new();
    let mut skips = Vec::new();
    let mut visited_dirs = HashSet::new();

    for target in &context.config.targets {
        let node = scan_path(&context, target, 0, &mut visited_dirs, &mut skips)
            .with_context(|| format!("failed to scan {}", target.display()))?;
        roots.push(node);
    }

    let total_tokens = roots.iter().map(|node| node.tokens).sum();
    let total_files = roots.iter().map(|node| node.file_count).sum();
    let total_skipped = roots.iter().map(|node| node.skipped_count).sum();
    let gemini_total_skipped = roots.iter().map(|node| node.gemini_skipped_count).sum();
    let gemini_sum = roots.iter().filter_map(|node| node.gemini_tokens).sum();
    let gemini_success = roots.iter().any(|node| node.gemini_tokens.is_some());
    let gemini_total_tokens = if config.gemini {
        if gemini_success || gemini_total_skipped == 0 {
            Some(gemini_sum)
        } else {
            None
        }
    } else {
        None
    };

    Ok(Report {
        roots,
        skips,
        total_tokens,
        total_files,
        total_skipped,
        gemini_total_tokens,
        gemini_total_skipped,
    })
}

fn collect_entries(node: &Node, config: &Config, entries: &mut Vec<Node>) {
    let within_depth = config.max_depth.is_none_or(|max| node.depth <= max);
    for child in &node.children {
        collect_entries(child, config, entries);
    }

    if !within_depth {
        return;
    }

    match node.kind {
        EntryKind::Directory => entries.push(strip_children(node)),
        EntryKind::File if node.depth == 0 => entries.push(strip_children(node)),
        EntryKind::File
            if config.all && (node.method != Method::Skipped || node.gemini_tokens.is_some()) =>
        {
            entries.push(strip_children(node))
        }
        EntryKind::File => {}
    }
}

fn strip_children(node: &Node) -> Node {
    Node {
        path: node.path.clone(),
        kind: node.kind,
        tokens: node.tokens,
        file_count: node.file_count,
        skipped_count: node.skipped_count,
        method: node.method,
        gemini_tokens: node.gemini_tokens,
        gemini_skipped_count: node.gemini_skipped_count,
        gemini_method: node.gemini_method,
        gemini_error: node.gemini_error.clone(),
        depth: node.depth,
        children: Vec::new(),
    }
}

fn scan_path(
    context: &ScanContext,
    path: &Path,
    depth: usize,
    visited_dirs: &mut HashSet<PathBuf>,
    skips: &mut Vec<SkipRecord>,
) -> Result<Node> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("failed to read metadata for {}", path.display()))?;

    if is_hidden(path, &metadata) && !context.config.include_hidden && depth > 0 {
        return Ok(file_node(
            path,
            depth,
            LocalCount::hidden_omission(),
            GeminiCount::default(),
        ));
    }

    if metadata.file_type().is_symlink() {
        if !context.config.follow_symlinks {
            push_skip(
                skips,
                SkipBackend::Local,
                path,
                "symlink skipped",
                "symlink",
            );
            return Ok(file_node(
                path,
                depth,
                LocalCount::skipped(),
                GeminiCount::default(),
            ));
        }

        let target = fs::canonicalize(path)
            .with_context(|| format!("failed to resolve symlink {}", path.display()))?;
        return scan_path(context, &target, depth, visited_dirs, skips);
    }

    if metadata.is_dir() {
        return scan_directory(context, path, depth, visited_dirs, skips);
    }

    analyze_file(context, path, depth, skips)
}

fn scan_directory(
    context: &ScanContext,
    path: &Path,
    depth: usize,
    visited_dirs: &mut HashSet<PathBuf>,
    skips: &mut Vec<SkipRecord>,
) -> Result<Node> {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !visited_dirs.insert(canonical.clone()) {
        push_skip(
            skips,
            SkipBackend::Local,
            path,
            "symlink cycle detected",
            "directory",
        );
        return Ok(file_node(
            path,
            depth,
            LocalCount::skipped(),
            GeminiCount::default(),
        ));
    }

    let mut children = Vec::new();
    let mut tokens = 0u64;
    let mut file_count = 0u64;
    let mut skipped_count = 0u64;
    let mut gemini_sum = 0u64;
    let mut gemini_skipped_count = 0u64;
    let mut entries = fs::read_dir(path)
        .with_context(|| format!("failed to read directory {}", path.display()))?
        .collect::<std::io::Result<Vec<_>>>()
        .with_context(|| format!("failed to enumerate directory {}", path.display()))?;
    entries.sort_by_key(|entry| entry.path());

    for entry in entries {
        let child_path = entry.path();
        if !context.config.include_hidden {
            let child_meta = fs::symlink_metadata(&child_path)
                .with_context(|| format!("failed to read metadata for {}", child_path.display()))?;
            if is_hidden(&child_path, &child_meta) {
                continue;
            }
        }

        let child = scan_path(context, &child_path, depth + 1, visited_dirs, skips)?;
        tokens += child.tokens;
        file_count += child.file_count;
        skipped_count += child.skipped_count;
        gemini_skipped_count += child.gemini_skipped_count;
        if let Some(gemini_tokens) = child.gemini_tokens {
            gemini_sum += gemini_tokens;
        }
        children.push(child);
    }

    visited_dirs.remove(&canonical);

    let gemini_tokens = if context.config.gemini {
        if children.is_empty() {
            Some(0)
        } else if children.iter().any(|child| child.gemini_tokens.is_some()) {
            Some(gemini_sum)
        } else if gemini_skipped_count == 0 {
            Some(0)
        } else {
            None
        }
    } else {
        None
    };

    Ok(Node {
        path: path.to_path_buf(),
        kind: EntryKind::Directory,
        tokens,
        file_count,
        skipped_count,
        method: if children.is_empty() {
            Method::Mixed
        } else {
            collapse_method(&children)
        },
        gemini_tokens,
        gemini_skipped_count,
        gemini_method: collapse_gemini_method(&children),
        gemini_error: if context.config.gemini && gemini_skipped_count > 0 {
            Some(format!(
                "partial Gemini count: {gemini_skipped_count} child entries unavailable"
            ))
        } else {
            None
        },
        depth,
        children,
    })
}

fn analyze_file(
    context: &ScanContext,
    path: &Path,
    depth: usize,
    skips: &mut Vec<SkipRecord>,
) -> Result<Node> {
    let extension = path
        .extension()
        .and_then(OsStr::to_str)
        .map(|value| value.to_ascii_lowercase());

    if matches!(extension.as_deref(), Some("xlsx")) {
        return analyze_xlsx(context, path, depth, skips);
    }

    if matches!(extension.as_deref(), Some("pdf")) {
        return analyze_pdf(context, path, depth, skips);
    }

    if is_image_extension(extension.as_deref()) {
        if context.config.no_media {
            push_skip(
                skips,
                SkipBackend::Local,
                path,
                "media disabled by --no-media",
                "image",
            );
            return Ok(file_node(
                path,
                depth,
                LocalCount::skipped(),
                gemini_unavailable(
                    context,
                    path,
                    "image",
                    "Gemini image count disabled by --no-media",
                    skips,
                ),
            ));
        }
        return analyze_image(context, path, depth, skips);
    }

    if is_video_extension(extension.as_deref()) {
        if context.config.no_media {
            push_skip(
                skips,
                SkipBackend::Local,
                path,
                "media disabled by --no-media",
                "video",
            );
            return Ok(file_node(
                path,
                depth,
                LocalCount::skipped(),
                gemini_unavailable(
                    context,
                    path,
                    "video",
                    "Gemini video count disabled by --no-media",
                    skips,
                ),
            ));
        }
        return analyze_video(context, path, depth, skips);
    }

    analyze_text(context, path, depth, skips)
}

fn analyze_text(
    context: &ScanContext,
    path: &Path,
    depth: usize,
    skips: &mut Vec<SkipRecord>,
) -> Result<Node> {
    match decode_text_file(path) {
        Ok(text) => {
            let local = LocalCount::counted(
                context.tokenizer.encode_with_special_tokens(&text).len() as u64,
                Method::TextO200kBase,
            );
            let gemini =
                gemini_text_count(context, path, &text, GeminiMethod::ApiText, "text", skips)?;
            Ok(file_node(path, depth, local, gemini))
        }
        Err(reason) => {
            push_skip(
                skips,
                SkipBackend::Local,
                path,
                &reason,
                "binary_or_undecodable",
            );
            Ok(file_node(
                path,
                depth,
                LocalCount::skipped(),
                gemini_unavailable(
                    context,
                    path,
                    "binary_or_undecodable",
                    &format!("Gemini count unavailable: {reason}"),
                    skips,
                ),
            ))
        }
    }
}

fn analyze_xlsx(
    context: &ScanContext,
    path: &Path,
    depth: usize,
    skips: &mut Vec<SkipRecord>,
) -> Result<Node> {
    match extract_xlsx_text(path) {
        Ok(text) => {
            let local = LocalCount::counted(
                context.tokenizer.encode_with_special_tokens(&text).len() as u64,
                Method::XlsxExtractedText,
            );
            let gemini = gemini_text_count(
                context,
                path,
                &text,
                GeminiMethod::ApiXlsxExtractedText,
                "xlsx",
                skips,
            )?;
            Ok(file_node(path, depth, local, gemini))
        }
        Err(err) => {
            let reason = format!("xlsx extraction failed: {err}");
            push_skip(skips, SkipBackend::Local, path, &reason, "xlsx");
            Ok(file_node(
                path,
                depth,
                LocalCount::skipped(),
                gemini_unavailable(
                    context,
                    path,
                    "xlsx",
                    &format!("Gemini count unavailable: {reason}"),
                    skips,
                ),
            ))
        }
    }
}

fn analyze_pdf(
    context: &ScanContext,
    path: &Path,
    depth: usize,
    skips: &mut Vec<SkipRecord>,
) -> Result<Node> {
    // Local count: tokenize the extracted page text (no OCR). The Gemini
    // count below is independent of this, so a scanned/image-only PDF can
    // still get a remote count even when local extraction yields nothing.
    let local = match extract_pdf_text(path) {
        Ok(text) => LocalCount::counted(
            context.tokenizer.encode_with_special_tokens(&text).len() as u64,
            Method::PdfExtractedText,
        ),
        Err(err) => {
            push_skip(
                skips,
                SkipBackend::Local,
                path,
                &format!("pdf extraction failed: {err}"),
                "pdf",
            );
            LocalCount::skipped()
        }
    };

    // Gemini count: send the raw PDF inline as a native document so Gemini
    // counts it the way it would actually receive it (mirrors analyze_image).
    let gemini = if context.config.gemini {
        match fs::read(path) {
            Ok(bytes) => match context
                .gemini
                .as_ref()
                .expect("Gemini client exists when enabled")
                .count_inline_image(&context.config.gemini_model, "application/pdf", &bytes)
            {
                Ok(response) => GeminiCount {
                    tokens: Some(response.total_tokens),
                    skipped_count: 0,
                    method: Some(GeminiMethod::ApiInlinePdf),
                    error: None,
                },
                Err(err) => {
                    let reason = format!("Gemini pdf count failed: {err}");
                    push_skip(skips, SkipBackend::Gemini, path, &reason, "pdf");
                    GeminiCount {
                        tokens: None,
                        skipped_count: 1,
                        method: None,
                        error: Some(reason),
                    }
                }
            },
            Err(err) => {
                let reason = format!("failed to read pdf for Gemini count: {err}");
                push_skip(skips, SkipBackend::Gemini, path, &reason, "pdf");
                GeminiCount {
                    tokens: None,
                    skipped_count: 1,
                    method: None,
                    error: Some(reason),
                }
            }
        }
    } else {
        GeminiCount::default()
    };

    Ok(file_node(path, depth, local, gemini))
}

fn analyze_image(
    context: &ScanContext,
    path: &Path,
    depth: usize,
    skips: &mut Vec<SkipRecord>,
) -> Result<Node> {
    let local = match image::image_dimensions(path) {
        Ok((width, height)) => LocalCount::counted(
            context
                .config
                .model
                .estimate_image_tokens(width, height, context.config.image_detail),
            Method::ImageEstimate,
        ),
        Err(err) => {
            push_skip(
                skips,
                SkipBackend::Local,
                path,
                &format!("image probe failed: {err}"),
                "image",
            );
            LocalCount::skipped()
        }
    };

    let gemini = if context.config.gemini {
        match fs::read(path) {
            Ok(bytes) => match context
                .gemini
                .as_ref()
                .expect("Gemini client exists when enabled")
                .count_inline_image(&context.config.gemini_model, image_mime_type(path), &bytes)
            {
                Ok(response) => GeminiCount {
                    tokens: Some(response.total_tokens),
                    skipped_count: 0,
                    method: Some(GeminiMethod::ApiInlineImage),
                    error: None,
                },
                Err(err) => {
                    let reason = format!("Gemini image count failed: {err}");
                    push_skip(skips, SkipBackend::Gemini, path, &reason, "image");
                    GeminiCount {
                        tokens: None,
                        skipped_count: 1,
                        method: None,
                        error: Some(reason),
                    }
                }
            },
            Err(err) => {
                let reason = format!("failed to read image for Gemini count: {err}");
                push_skip(skips, SkipBackend::Gemini, path, &reason, "image");
                GeminiCount {
                    tokens: None,
                    skipped_count: 1,
                    method: None,
                    error: Some(reason),
                }
            }
        }
    } else {
        GeminiCount::default()
    };

    Ok(file_node(path, depth, local, gemini))
}

fn analyze_video(
    context: &ScanContext,
    path: &Path,
    depth: usize,
    skips: &mut Vec<SkipRecord>,
) -> Result<Node> {
    let local = match probe_video(path) {
        Ok(metadata) => {
            let per_frame = context.config.model.estimate_image_tokens(
                metadata.width,
                metadata.height,
                context.config.image_detail,
            );
            let frame_count =
                ((metadata.duration_seconds * context.config.video_fps).ceil() as u64).max(1);
            LocalCount::counted(
                per_frame.saturating_mul(frame_count),
                Method::VideoFrameProxy,
            )
        }
        Err(err) => {
            push_skip(
                skips,
                SkipBackend::Local,
                path,
                &format!("video probe failed: {err}"),
                "video",
            );
            LocalCount::skipped()
        }
    };

    let gemini = if context.config.gemini {
        match context
            .gemini
            .as_ref()
            .expect("Gemini client exists when enabled")
            .count_uploaded_video(&context.config.gemini_model, path, video_mime_type(path))
        {
            Ok(response) => GeminiCount {
                tokens: Some(response.total_tokens),
                skipped_count: 0,
                method: Some(GeminiMethod::ApiUploadedVideo),
                error: None,
            },
            Err(err) => {
                let reason = format!("Gemini video count failed: {err}");
                push_skip(skips, SkipBackend::Gemini, path, &reason, "video");
                GeminiCount {
                    tokens: None,
                    skipped_count: 1,
                    method: None,
                    error: Some(reason),
                }
            }
        }
    } else {
        GeminiCount::default()
    };

    Ok(file_node(path, depth, local, gemini))
}

fn file_node(path: &Path, depth: usize, local: LocalCount, gemini: GeminiCount) -> Node {
    Node {
        path: path.to_path_buf(),
        kind: EntryKind::File,
        tokens: local.tokens,
        file_count: local.file_count,
        skipped_count: local.skipped_count,
        method: local.method,
        gemini_tokens: gemini.tokens,
        gemini_skipped_count: gemini.skipped_count,
        gemini_method: gemini.method,
        gemini_error: gemini.error,
        depth,
        children: Vec::new(),
    }
}

fn gemini_text_count(
    context: &ScanContext,
    path: &Path,
    text: &str,
    method: GeminiMethod,
    detected_type: &str,
    skips: &mut Vec<SkipRecord>,
) -> Result<GeminiCount> {
    if !context.config.gemini {
        return Ok(GeminiCount::default());
    }

    if text.is_empty() {
        return Ok(GeminiCount {
            tokens: Some(0),
            skipped_count: 0,
            method: Some(method),
            error: None,
        });
    }

    match context
        .gemini
        .as_ref()
        .expect("Gemini client exists when enabled")
        .count_text(&context.config.gemini_model, text)
    {
        Ok(response) => Ok(GeminiCount {
            tokens: Some(response.total_tokens),
            skipped_count: 0,
            method: Some(method),
            error: None,
        }),
        Err(err) => {
            let reason = format!("Gemini text count failed: {err}");
            push_skip(skips, SkipBackend::Gemini, path, &reason, detected_type);
            Ok(GeminiCount {
                tokens: None,
                skipped_count: 1,
                method: None,
                error: Some(reason),
            })
        }
    }
}

fn gemini_unavailable(
    context: &ScanContext,
    path: &Path,
    detected_type: &str,
    reason: &str,
    skips: &mut Vec<SkipRecord>,
) -> GeminiCount {
    if !context.config.gemini {
        return GeminiCount::default();
    }

    push_skip(skips, SkipBackend::Gemini, path, reason, detected_type);
    GeminiCount {
        tokens: None,
        skipped_count: 1,
        method: None,
        error: Some(reason.to_string()),
    }
}

fn collapse_method(children: &[Node]) -> Method {
    let mut iter = children
        .iter()
        .filter(|child| child.method != Method::Skipped);
    let Some(first) = iter.next() else {
        return Method::Skipped;
    };

    if iter.all(|child| child.method == first.method) {
        first.method
    } else {
        Method::Mixed
    }
}

fn collapse_gemini_method(children: &[Node]) -> Option<GeminiMethod> {
    let mut iter = children.iter().filter_map(|child| child.gemini_method);
    let first = iter.next()?;
    if iter.all(|method| method == first) {
        Some(first)
    } else {
        Some(GeminiMethod::Mixed)
    }
}

fn push_skip(
    skips: &mut Vec<SkipRecord>,
    backend: SkipBackend,
    path: &Path,
    reason: &str,
    detected_type: &str,
) {
    skips.push(SkipRecord {
        backend,
        path: path.display().to_string(),
        reason: reason.to_string(),
        detected_type: detected_type.to_string(),
    });
}

fn is_image_extension(extension: Option<&str>) -> bool {
    matches!(
        extension,
        Some("png" | "jpg" | "jpeg" | "gif" | "bmp" | "tif" | "tiff" | "webp")
    )
}

fn is_video_extension(extension: Option<&str>) -> bool {
    matches!(
        extension,
        Some("mp4" | "mov" | "m4v" | "avi" | "mkv" | "webm" | "mpeg" | "mpg")
    )
}

fn image_mime_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(OsStr::to_str)
        .map(|value| value.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("bmp") => "image/bmp",
        Some("tif" | "tiff") => "image/tiff",
        Some("webp") => "image/webp",
        _ => "application/octet-stream",
    }
}

fn video_mime_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(OsStr::to_str)
        .map(|value| value.to_ascii_lowercase())
        .as_deref()
    {
        Some("mp4" | "m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("avi") => "video/x-msvideo",
        Some("mkv") => "video/x-matroska",
        Some("webm") => "video/webm",
        Some("mpeg" | "mpg") => "video/mpeg",
        _ => "application/octet-stream",
    }
}

fn is_hidden(path: &Path, metadata: &fs::Metadata) -> bool {
    if let Some(name) = path.file_name().and_then(OsStr::to_str)
        && name.starts_with('.')
        && name != "."
        && name != ".."
    {
        return true;
    }

    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
        return metadata.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0;
    }

    #[cfg(not(windows))]
    {
        let _ = metadata;
        false
    }
}

#[derive(Debug, Deserialize)]
struct FfprobeOutput {
    streams: Vec<FfprobeStream>,
    format: Option<FfprobeFormat>,
}

#[derive(Debug, Deserialize)]
struct FfprobeStream {
    codec_type: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    duration: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FfprobeFormat {
    duration: Option<String>,
}

#[derive(Debug)]
struct VideoMetadata {
    width: u32,
    height: u32,
    duration_seconds: f64,
}

fn probe_video(path: &Path) -> Result<VideoMetadata> {
    let output = Command::new("ffprobe")
        .arg("-v")
        .arg("quiet")
        .arg("-print_format")
        .arg("json")
        .arg("-show_streams")
        .arg("-show_format")
        .arg(path)
        .output()
        .with_context(|| "ffprobe is required for video estimates and was not found on PATH")?;

    if !output.status.success() {
        return Err(anyhow!(
            "ffprobe exited with status {}",
            output.status.code().unwrap_or(-1)
        ));
    }

    let parsed: FfprobeOutput =
        serde_json::from_slice(&output.stdout).context("failed to parse ffprobe JSON output")?;
    let stream = parsed
        .streams
        .into_iter()
        .find(|stream| stream.codec_type.as_deref() == Some("video"))
        .ok_or_else(|| anyhow!("no video stream found"))?;

    let width = stream.width.ok_or_else(|| anyhow!("missing video width"))?;
    let height = stream
        .height
        .ok_or_else(|| anyhow!("missing video height"))?;
    let duration_string = stream
        .duration
        .or_else(|| parsed.format.and_then(|format| format.duration))
        .ok_or_else(|| anyhow!("missing video duration"))?;
    let duration_seconds = duration_string
        .parse::<f64>()
        .context("invalid video duration")?;

    if duration_seconds <= 0.0 {
        return Err(anyhow!("video duration must be positive"));
    }

    Ok(VideoMetadata {
        width,
        height,
        duration_seconds,
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use mockito::{Matcher, Server};
    use tempfile::tempdir;

    use super::*;
    use crate::Config;
    use crate::model::{ImageDetail, Model};

    #[test]
    fn human_hidden_detection_works_for_dotfiles() {
        let path = PathBuf::from(".env");
        let temp_dir = tempfile::tempdir().unwrap();
        let hidden_file = temp_dir.path().join(path);
        std::fs::write(&hidden_file, "x").unwrap();
        let metadata = fs::symlink_metadata(&hidden_file).unwrap();
        assert!(is_hidden(&hidden_file, &metadata));
    }

    #[test]
    fn video_proxy_is_duration_scaled() {
        let per_frame = Model::Gpt41.estimate_image_tokens(1024, 1024, ImageDetail::High);
        let duration_seconds = 2.2f64;
        let frame_count = ((duration_seconds * 1.0).ceil() as u64).max(1);
        assert_eq!(frame_count, 3);
        assert_eq!(per_frame * frame_count, 2295);
    }

    #[test]
    #[ignore = "requires local TCP sockets for mockito"]
    fn gemini_partial_failures_do_not_abort_scan() {
        let mut server = Server::new();
        let _alpha = server
            .mock("POST", "/v1beta/models/gemini-2.0-flash:countTokens")
            .match_query(Matcher::UrlEncoded("key".into(), "test-key".into()))
            .match_body(Matcher::Regex("alpha".into()))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"totalTokens":10}"#)
            .create();
        let _beta = server
            .mock("POST", "/v1beta/models/gemini-2.0-flash:countTokens")
            .match_query(Matcher::UrlEncoded("key".into(), "test-key".into()))
            .match_body(Matcher::Regex("beta".into()))
            .with_status(500)
            .with_body("boom")
            .create();

        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("a.txt"), "alpha").unwrap();
        fs::write(root.join("b.txt"), "beta").unwrap();

        let config = Config {
            targets: vec![root.to_path_buf()],
            summarize: true,
            all: false,
            max_depth: None,
            human_readable: false,
            json: false,
            learn: false,
            model: Model::Gpt41,
            gemini: true,
            gemini_model: "gemini-2.0-flash".to_string(),
            gemini_api_key: Some("test-key".to_string()),
            gemini_api_base: server.url(),
            image_detail: ImageDetail::High,
            video_fps: 1.0,
            include_hidden: false,
            follow_symlinks: false,
            no_media: false,
            verbose_skips: false,
        };

        let report = scan_targets(&config).unwrap();
        assert_eq!(report.total_files, 2);
        assert_eq!(report.gemini_total_tokens, Some(10));
        assert_eq!(report.gemini_total_skipped, 1);
        assert_eq!(report.skips.len(), 1);
        assert_eq!(report.skips[0].backend, SkipBackend::Gemini);

        let root_node = report.entries_for_output(&config).pop().unwrap();
        assert_eq!(root_node.gemini_tokens, Some(10));
        assert_eq!(root_node.gemini_skipped_count, 1);
        assert!(root_node.gemini_error.is_some());
    }
}
