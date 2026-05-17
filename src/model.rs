use clap::ValueEnum;
use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize, ValueEnum, PartialEq, Eq)]
pub enum Model {
    #[serde(rename = "gpt-4.1")]
    #[value(name = "gpt-4.1")]
    Gpt41,
    #[serde(rename = "gpt-4.1-mini")]
    #[value(name = "gpt-4.1-mini")]
    Gpt41Mini,
    #[serde(rename = "gpt-4.1-nano")]
    #[value(name = "gpt-4.1-nano")]
    Gpt41Nano,
}

#[derive(Debug, Clone, Copy, Serialize, ValueEnum, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ImageDetail {
    Low,
    High,
}

impl Model {
    pub fn tokenizer_name(self) -> &'static str {
        "o200k_base"
    }

    pub fn estimate_image_tokens(self, width: u32, height: u32, detail: ImageDetail) -> u64 {
        match self {
            Self::Gpt41 => estimate_gpt41_image(width, height, detail),
            Self::Gpt41Mini => estimate_patch_image(width, height, 1.62),
            Self::Gpt41Nano => estimate_patch_image(width, height, 2.46),
        }
    }
}

fn estimate_gpt41_image(width: u32, height: u32, detail: ImageDetail) -> u64 {
    if matches!(detail, ImageDetail::Low) {
        return 85;
    }

    let (mut scaled_width, mut scaled_height) = (width as f64, height as f64);

    if scaled_width > 2048.0 || scaled_height > 2048.0 {
        let shrink = (2048.0 / scaled_width).min(2048.0 / scaled_height);
        scaled_width *= shrink;
        scaled_height *= shrink;
    }

    let shortest = scaled_width.min(scaled_height);
    if shortest > 0.0 {
        let scale_to_shortest = 768.0 / shortest;
        scaled_width *= scale_to_shortest;
        scaled_height *= scale_to_shortest;
    }

    let tiles_wide = (scaled_width / 512.0).ceil() as u64;
    let tiles_high = (scaled_height / 512.0).ceil() as u64;
    85 + 170 * tiles_wide * tiles_high
}

fn estimate_patch_image(width: u32, height: u32, multiplier: f64) -> u64 {
    let mut scaled_width = width as f64;
    let mut scaled_height = height as f64;
    let patch_budget = 1536.0;
    let patch_area = 32.0 * 32.0;
    let current_patches = (scaled_width * scaled_height) / patch_area;

    if current_patches > patch_budget {
        let shrink = (patch_budget / current_patches).sqrt();
        scaled_width *= shrink;
        scaled_height *= shrink;
    }

    let patches_wide = (scaled_width / 32.0).ceil() as u64;
    let patches_high = (scaled_height / 32.0).ceil() as u64;
    let patches = patches_wide * patches_high;
    (patches as f64 * multiplier).ceil() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpt41_low_detail_is_constant() {
        assert_eq!(
            Model::Gpt41.estimate_image_tokens(512, 512, ImageDetail::Low),
            85
        );
        assert_eq!(
            Model::Gpt41.estimate_image_tokens(4096, 4096, ImageDetail::Low),
            85
        );
    }

    #[test]
    fn gpt41_high_detail_matches_known_example() {
        assert_eq!(
            Model::Gpt41.estimate_image_tokens(1024, 1024, ImageDetail::High),
            765
        );
    }

    #[test]
    fn gpt41_mini_uses_patch_budget() {
        assert_eq!(
            Model::Gpt41Mini.estimate_image_tokens(1024, 1024, ImageDetail::High),
            1659
        );
    }
}
