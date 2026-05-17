use std::path::PathBuf;

use clap::{ArgAction, Parser, ValueEnum};

use crate::model::{ImageDetail, Model};

#[derive(Debug, Clone, Parser)]
#[command(
    name = "tu",
    version,
    about = "Estimate token usage for files and directories",
    disable_help_flag = true
)]
pub struct Cli {
    #[arg(value_name = "PATH")]
    pub paths: Vec<PathBuf>,

    #[arg(short = 's', long)]
    pub summarize: bool,

    #[arg(short = 'a', long)]
    pub all: bool,

    #[arg(short = 'd', long, value_name = "N")]
    pub max_depth: Option<usize>,

    #[arg(short = 'h', long = "human-readable")]
    pub human_readable: bool,

    #[arg(long)]
    pub json: bool,

    #[arg(long, conflicts_with = "json")]
    pub learn: bool,

    #[arg(long, value_enum, default_value_t = Model::Gpt41)]
    pub model: Model,

    #[arg(long)]
    pub gemini: bool,

    #[arg(long, default_value = "gemini-2.0-flash")]
    pub gemini_model: String,

    #[arg(long, value_enum, default_value_t = ImageDetail::High)]
    pub image_detail: ImageDetail,

    #[arg(long, default_value_t = 1.0)]
    pub video_fps: f64,

    #[arg(long)]
    pub include_hidden: bool,

    #[arg(long)]
    pub follow_symlinks: bool,

    #[arg(long)]
    pub no_media: bool,

    #[arg(long)]
    pub verbose_skips: bool,

    #[arg(long = "help", action = ArgAction::Help, help = "Print help")]
    pub help: Option<bool>,
}

#[allow(dead_code)]
fn _assert_value_enum<T: ValueEnum>() {}
