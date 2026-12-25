//! Every model, size, shape and price, in one place. Prices are Google's published ones, read on 2026-12-24 from
//! ai.google.dev/gemini-api/docs/pricing, in millionths of a dollar.

use super::types::{ImageOptions, ModelInfo, ReferencePrice, SizePrice, When};
use super::{err, Result};

pub const DEFAULT_MODEL: &str = "gemini-nano-banana-3";
/// The only model that can enlarge a picture without changing it.
pub const UPSCALE_MODEL: &str = "gemini-nano-banana-3";
pub const PROMPT_MODEL: &str = "gemini-3.5-flash-lite";
pub const MAX_REFERENCES: usize = 14;

const SHAPES: [&str; 14] = ["16:9", "1:1", "4:5", "9:16", "4:3", "3:4", "3:2", "2:3", "5:4", "21:9", "1:4", "4:1", "1:8", "8:1"];

struct Model {
    id: &'static str,
    name: &'static str,
    can_upscale: bool,
    /// Size, price now, price in a batch.
    prices: [(&'static str, i64, i64); 3],
}

const MODELS: [Model; 2] = [
    Model { id: DEFAULT_MODEL, name: "Nano Banana 3", can_upscale: true, prices: [("1K", 33_600, 16_800), ("2K", 50_400, 25_200), ("4K", 113_000, 56_700)] },
    Model { id: "gemini-nano-banana-2.1", name: "Nano Banana 2.1", can_upscale: false, prices: [("1K", 33_600, 16_800), ("2K", 50_400, 25_200), ("4K", 113_000, 56_700)] },
];

/// Every picture sent along (a reference, or the one being changed or enlarged) is 1,120 tokens at $1.50 a million.
const INPUT_PICTURE_NOW: i64 = 1_680;
const INPUT_PICTURE_BATCH: i64 = 840;

/// Prompt writing: $0.30 a million tokens in, $2.50 a million out. The request caps what comes out, so this is a ceiling.
pub const PROMPT_TOKENS_EACH: i64 = 1_024;
const PROMPT_TOKENS_IN: i64 = 1_000;

pub fn models() -> Vec<ModelInfo> {
    MODELS
        .iter()
        .map(|m| ModelInfo {
            id: m.id.into(),
            name: m.name.into(),
            can_upscale: m.can_upscale,
            shapes: SHAPES.iter().map(|s| s.to_string()).collect(),
            prices: m.prices.iter().map(|(size, now, batch)| SizePrice { size: size.to_string(), now: dollars(*now), batch: dollars(*batch) }).collect(),
            reference: ReferencePrice { now: dollars(INPUT_PICTURE_NOW), batch: dollars(INPUT_PICTURE_BATCH) },
        })
        .collect()
}

/// The name people know, or the id when it is not one of ours.
pub fn model_name(id: &str) -> String {
    MODELS.iter().find(|m| m.id == id).map_or_else(|| super::rules::one_line(id), |m| m.name.into())
}

pub fn dollars(micros: i64) -> f64 {
    micros as f64 / 1_000_000.0
}

pub fn micros(dollars: f64) -> i64 {
    (dollars * 1_000_000.0).round() as i64
}

/// The price of one picture, or None when Google has not published one: such a picture is never sent.
fn price(model: &str, size: &str, when: When) -> Option<i64> {
    let m = MODELS.iter().find(|m| m.id == model)?;
    let (_, now, batch) = m.prices.iter().find(|(s, _, _)| *s == size)?;
    Some(if when == When::Now { *now } else { *batch })
}

pub fn picture_cost(options: &ImageOptions, pictures_sent: usize) -> Result<i64> {
    let base = price(&options.model, &options.size, options.when)
        .ok_or_else(|| err("no_price", format!("{} at {} has no known price, so it cannot be used.", options.model, options.size)))?;
    let each = if options.when == When::Now { INPUT_PICTURE_NOW } else { INPUT_PICTURE_BATCH };
    Ok(base + each * pictures_sent as i64)
}

pub fn upscale_options(size: &str, shape: &str, when: When) -> ImageOptions {
    ImageOptions { model: UPSCALE_MODEL.into(), size: size.into(), shape: shape.into(), when }
}

pub fn prompts_cost(per_idea: u8) -> i64 {
    prompts_cost_of(PROMPT_TOKENS_IN, PROMPT_TOKENS_EACH * per_idea as i64)
}

pub fn prompts_cost_of(tokens_in: i64, tokens_out: i64) -> i64 {
    (tokens_in * 3 + tokens_out * 25 + 9) / 10
}

pub fn check_options(options: &ImageOptions) -> Result<()> {
    picture_cost(options, 0)?;
    if !SHAPES.contains(&options.shape.as_str()) {
        return Err(err("bad_shape", format!("{} is not a shape this model can make.", options.shape)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(model: &str, size: &str, when: When) -> ImageOptions {
        ImageOptions { model: model.into(), size: size.into(), shape: "16:9".into(), when }
    }

    #[test]
    fn a_batch_costs_half() {
        assert_eq!(picture_cost(&opts(DEFAULT_MODEL, "1K", When::Now), 0).unwrap(), 33_600);
        assert_eq!(picture_cost(&opts(DEFAULT_MODEL, "1K", When::Batch), 0).unwrap(), 16_800);
        assert_eq!(picture_cost(&opts(DEFAULT_MODEL, "4K", When::Batch), 1).unwrap(), 57_540);
    }

    #[test]
    fn a_model_or_size_without_a_price_is_refused() {
        assert_eq!(check_options(&opts("gemini-imaginary", "1K", When::Now)).unwrap_err().code, "no_price");
        assert_eq!(check_options(&opts(DEFAULT_MODEL, "8K", When::Now)).unwrap_err().code, "no_price");
    }

    #[test]
    fn money_goes_there_and_back() {
        assert_eq!(micros(dollars(56_700)), 56_700);
        assert_eq!(prompts_cost_of(1_000_000, 1_000_000), 2_800_000);
    }
}
