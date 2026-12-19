//! What the API use costs: the tokens each answer reports, priced by model.
//!
//! The prices are OpenAI's list prices in US dollars, copied from the model pages of the API
//! documentation in December 2026 (GPT-Live-1.2 and GPT-6.3 Astra from their model pages of
//! 19 December). They are an estimate: discounts, taxes and price changes
//! are not known here.

use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Tokens used by one request, as the service reported them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Usage {
    /// One reply of the realtime model. Each input count includes its cached part.
    Realtime {
        /// Text tokens read.
        text_in: u64,
        /// Of `text_in`, the tokens read from the cache.
        cached_text_in: u64,
        /// Audio tokens heard.
        audio_in: u64,
        /// Of `audio_in`, the tokens read from the cache.
        cached_audio_in: u64,
        /// Picture tokens seen.
        image_in: u64,
        /// Of `image_in`, the tokens read from the cache.
        cached_image_in: u64,
        /// Text tokens written.
        text_out: u64,
        /// Audio tokens spoken.
        audio_out: u64,
    },
    /// The transcription of one piece of the person's speech, by [`TRANSCRIPTION_MODEL`].
    Transcription {
        /// Audio tokens heard.
        audio_in: u64,
        /// Text tokens read.
        text_in: u64,
        /// Text tokens written.
        text_out: u64,
    },
    /// A stretch of a GPT-Live session, billed by the second whether anyone speaks or not.
    Live {
        /// Seconds of active inference.
        active_seconds: u64,
        /// Seconds on standby, at the lower rate.
        paused_seconds: u64,
        /// The screen was shared as video, which costs more per active minute.
        with_video: bool,
    },
    /// One answer of a text model through the Responses API, pictures included in `input`.
    Text {
        /// Tokens read.
        input: u64,
        /// Of `input`, the tokens read from the cache.
        cached_input: u64,
        /// Of `input`, the tokens written to the cache, billed above the ordinary rate.
        cache_write: u64,
        /// Tokens written, reasoning included.
        output: u64,
    },
}

/// The model that writes down what the person says.
pub const TRANSCRIPTION_MODEL: &str = "gpt-4o-mini-transcribe";

/// Prices in US dollars per million tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RealtimePrices {
    text_in: f64,
    cached_text_in: f64,
    audio_in: f64,
    cached_audio_in: f64,
    image_in: f64,
    cached_image_in: f64,
    text_out: f64,
    audio_out: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct TextPrices {
    input: f64,
    cached_input: f64,
    /// Writing to the cache, for the default 30-minute lifetime: 1.25 times `input`.
    cache_write: f64,
    output: f64,
}

fn realtime_prices(model: &str) -> Option<RealtimePrices> {
    is_model(model, "gpt-realtime-2.1").then_some(RealtimePrices {
        text_in: 4.0,
        cached_text_in: 0.4,
        audio_in: 32.0,
        cached_audio_in: 0.4,
        image_in: 5.0,
        cached_image_in: 0.5,
        text_out: 24.0,
        audio_out: 64.0,
    })
}

/// US dollars per minute of a GPT-Live session: active, active with video, then on standby.
fn live_prices(model: &str) -> Option<(f64, f64, f64)> {
    is_model(model, "gpt-live-1.2").then_some((0.05, 0.07, 0.02))
}

fn text_prices(model: &str) -> Option<TextPrices> {
    if is_model(model, "gpt-6.3-astra") {
        return Some(TextPrices { input: 8.0, cached_input: 0.4, cache_write: 10.0, output: 40.0 });
    }
    is_model(model, "gpt-6-luna").then_some(TextPrices {
        input: 0.1,
        cached_input: 0.01,
        cache_write: 0.125,
        output: 0.5,
    })
}

/// True when `model` is `family` or one of its dated snapshots, such as `family-2026-11-02`.
/// A longer name such as `family-mini` is another model with other prices.
fn is_model(model: &str, family: &str) -> bool {
    model.strip_prefix(family).is_some_and(|rest| {
        rest.is_empty()
            || rest.strip_prefix('-').is_some_and(|date| date.starts_with(|c: char| c.is_ascii_digit()))
    })
}

/// What `usage` cost in US dollars when `model` answered, or `None` when the model's prices are
/// not known. `model` is ignored for a transcription, which has its own model.
pub fn price(model: &str, usage: &Usage) -> Option<f64> {
    let per_million = |tokens: u64, price: f64| tokens as f64 * price / 1_000_000.0;
    match *usage {
        Usage::Realtime {
            text_in,
            cached_text_in,
            audio_in,
            cached_audio_in,
            image_in,
            cached_image_in,
            text_out,
            audio_out,
        } => {
            let prices = realtime_prices(model)?;
            Some(
                per_million(text_in.saturating_sub(cached_text_in), prices.text_in)
                    + per_million(cached_text_in, prices.cached_text_in)
                    + per_million(audio_in.saturating_sub(cached_audio_in), prices.audio_in)
                    + per_million(cached_audio_in, prices.cached_audio_in)
                    + per_million(image_in.saturating_sub(cached_image_in), prices.image_in)
                    + per_million(cached_image_in, prices.cached_image_in)
                    + per_million(text_out, prices.text_out)
                    + per_million(audio_out, prices.audio_out),
            )
        }
        Usage::Transcription { audio_in, text_in, text_out } => {
            Some(per_million(audio_in, 3.0) + per_million(text_in, 1.25) + per_million(text_out, 5.0))
        }
        Usage::Live { active_seconds, paused_seconds, with_video } => {
            let (audio, video, paused) = live_prices(model)?;
            let active = if with_video { video } else { audio };
            Some(active_seconds as f64 * active / 60.0 + paused_seconds as f64 * paused / 60.0)
        }
        Usage::Text { input, cached_input, cache_write, output } => {
            let prices = text_prices(model)?;
            let ordinary = input.saturating_sub(cached_input).saturating_sub(cache_write);
            Some(
                per_million(ordinary, prices.input)
                    + per_million(cached_input, prices.cached_input)
                    + per_million(cache_write, prices.cache_write)
                    + per_million(output, prices.output),
            )
        }
    }
}

fn count(value: &Value, pointer: &str) -> u64 {
    value.pointer(pointer).and_then(Value::as_u64).unwrap_or(0)
}

/// The usage in a realtime service event: a finished reply or a finished transcription.
/// `None` for any other event, or one without usage.
pub fn from_realtime_event(event: &Value) -> Option<Usage> {
    match event.get("type")?.as_str()? {
        "response.done" => {
            let usage = event.pointer("/response/usage")?;
            Some(Usage::Realtime {
                text_in: count(usage, "/input_token_details/text_tokens"),
                cached_text_in: count(usage, "/input_token_details/cached_tokens_details/text_tokens"),
                audio_in: count(usage, "/input_token_details/audio_tokens"),
                cached_audio_in: count(usage, "/input_token_details/cached_tokens_details/audio_tokens"),
                image_in: count(usage, "/input_token_details/image_tokens"),
                cached_image_in: count(usage, "/input_token_details/cached_tokens_details/image_tokens"),
                text_out: count(usage, "/output_token_details/text_tokens"),
                audio_out: count(usage, "/output_token_details/audio_tokens"),
            })
        }
        "conversation.item.input_audio_transcription.completed" => {
            let usage = event.get("usage")?;
            // A usage given in seconds instead of tokens is not priced here.
            (usage.get("type").and_then(Value::as_str) == Some("tokens")).then(|| Usage::Transcription {
                audio_in: count(usage, "/input_token_details/audio_tokens"),
                text_in: count(usage, "/input_token_details/text_tokens"),
                text_out: count(usage, "/output_tokens"),
            })
        }
        _ => None,
    }
}

/// The usage in a Responses API answer.
pub fn from_response(body: &Value) -> Option<Usage> {
    let usage = body.get("usage")?;
    Some(Usage::Text {
        input: count(usage, "/input_tokens"),
        cached_input: count(usage, "/input_tokens_details/cached_tokens"),
        cache_write: count(usage, "/input_tokens_details/cache_write_tokens"),
        output: count(usage, "/output_tokens"),
    })
}

/// The cost added up since the app started. Shared between threads.
#[derive(Debug, Default)]
pub struct Meter {
    /// Billionths of a dollar, so that the many small amounts add up without rounding.
    nanodollars: AtomicU64,
    /// Some use could not be priced, so the total is too low.
    is_partial: AtomicBool,
}

impl Meter {
    /// Adds the cost of `usage` by `model`.
    pub fn add(&self, model: &str, usage: &Usage) {
        match price(model, usage) {
            Some(dollars) => {
                // Rounded to the nearest billionth; a negative or broken amount adds nothing.
                let nanodollars = (dollars * 1e9).round();
                if nanodollars.is_finite() && nanodollars > 0.0 {
                    self.nanodollars.fetch_add(nanodollars as u64, Ordering::Relaxed);
                }
            }
            None => self.is_partial.store(true, Ordering::Relaxed),
        }
    }

    /// The total in US dollars.
    pub fn dollars(&self) -> f64 {
        self.nanodollars.load(Ordering::Relaxed) as f64 / 1e9
    }

    /// True when some use had no known price and is missing from the total.
    pub fn is_partial(&self) -> bool {
        self.is_partial.load(Ordering::Relaxed)
    }

    /// The total for the menu, such as `$0.042`: three decimals under a dollar, two above.
    pub fn summary(&self) -> String {
        let dollars = self.dollars();
        let amount = if dollars < 1.0 { format!("${dollars:.3}") } else { format!("${dollars:.2}") };
        if self.is_partial() { format!("{amount}+ (some use unpriced)") } else { amount }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_realtime_reply_is_priced_by_kind_and_cache() {
        let event = json!({
            "type": "response.done",
            "response": { "status": "completed", "usage": {
                "input_token_details": {
                    "text_tokens": 1_000_000, "audio_tokens": 100_000, "image_tokens": 200_000,
                    "cached_tokens": 600_000,
                    "cached_tokens_details": { "text_tokens": 500_000, "audio_tokens": 0, "image_tokens": 100_000 }
                },
                "output_token_details": { "text_tokens": 10_000, "audio_tokens": 50_000 }
            }}
        });
        let usage = from_realtime_event(&event).expect("usage");
        // 0.5M text at $4, 0.5M cached text at $0.4, 0.1M audio at $32, 0.1M image at $5,
        // 0.1M cached image at $0.5, 10k text out at $24, 50k audio out at $64.
        let expected = 2.0 + 0.2 + 3.2 + 0.5 + 0.05 + 0.24 + 3.2;
        let cost = price("gpt-realtime-2.1", &usage).expect("priced");
        assert!((cost - expected).abs() < 1e-9, "{cost}");
    }

    #[test]
    fn a_transcription_in_tokens_is_priced() {
        let event = json!({
            "type": "conversation.item.input_audio_transcription.completed",
            "usage": { "type": "tokens", "input_tokens": 1_000_000, "output_tokens": 200_000,
                "input_token_details": { "audio_tokens": 1_000_000, "text_tokens": 0 } }
        });
        let usage = from_realtime_event(&event).expect("usage");
        let cost = price("anything", &usage).expect("priced");
        assert!((cost - 4.0).abs() < 1e-9, "{cost}");
        let seconds = json!({
            "type": "conversation.item.input_audio_transcription.completed",
            "usage": { "type": "duration", "seconds": 3 }
        });
        assert_eq!(from_realtime_event(&seconds), None);
    }

    #[test]
    fn a_responses_answer_is_priced() {
        let body = json!({ "usage": { "input_tokens": 2_000_000, "input_tokens_details": { "cached_tokens": 1_000_000 }, "output_tokens": 1_000_000 } });
        let cost = price("gpt-6-luna", &from_response(&body).expect("usage")).expect("priced");
        assert!((cost - (0.1 + 0.01 + 0.5)).abs() < 1e-9, "{cost}");
    }

    #[test]
    fn astra_prices_cache_writes_apart() {
        // 12,000 read: 4,000 from the cache, 7,000 written to it, 1,000 ordinary.
        let body = json!({ "usage": { "input_tokens": 12_000, "output_tokens": 1_000,
            "input_tokens_details": { "cached_tokens": 4_000, "cache_write_tokens": 7_000 } } });
        let cost = price("gpt-6.3-astra", &from_response(&body).expect("usage")).expect("priced");
        let expected = (1_000.0 * 8.0 + 4_000.0 * 0.4 + 7_000.0 * 10.0 + 1_000.0 * 40.0) / 1_000_000.0;
        assert!((cost - expected).abs() < 1e-12, "{cost}");
        assert_eq!(price("gpt-6.3-astra-healthcare", &from_response(&body).expect("usage")), None);
    }

    #[test]
    fn a_live_session_is_priced_by_the_minute() {
        let usage = Usage::Live { active_seconds: 120, paused_seconds: 60, with_video: false };
        let cost = price("gpt-live-1.2", &usage).expect("priced");
        assert!((cost - (0.10 + 0.02)).abs() < 1e-9, "{cost}");
        let video = Usage::Live { active_seconds: 120, paused_seconds: 60, with_video: true };
        let cost = price("gpt-live-1.2", &video).expect("priced");
        assert!((cost - (0.14 + 0.02)).abs() < 1e-9, "{cost}");
        assert_eq!(price("gpt-live-1.1", &usage), None);
    }

    #[test]
    fn snapshots_share_prices_but_other_models_do_not() {
        assert!(is_model("gpt-realtime-2.1", "gpt-realtime-2.1"));
        assert!(is_model("gpt-realtime-2.1-2026-11-02", "gpt-realtime-2.1"));
        assert!(!is_model("gpt-realtime-2.1-mini", "gpt-realtime-2.1"));
        assert!(!is_model("gpt-realtime-2", "gpt-realtime-2.1"));
    }

    #[test]
    fn events_without_usage_add_nothing() {
        assert_eq!(from_realtime_event(&json!({ "type": "response.done", "response": {} })), None);
        assert_eq!(from_realtime_event(&json!({ "type": "session.updated" })), None);
    }

    #[test]
    fn the_meter_adds_up_and_marks_unpriced_use() {
        let meter = Meter::default();
        assert_eq!(meter.summary(), "$0.000");
        let text = Usage::Text { input: 1_000_000, cached_input: 0, cache_write: 0, output: 0 };
        meter.add("gpt-6-luna", &text);
        meter.add("gpt-6-luna", &text);
        assert_eq!(meter.summary(), "$0.200");
        meter.add("some-other-model", &text);
        assert!(meter.is_partial());
        assert_eq!(meter.summary(), "$0.200+ (some use unpriced)");
        meter
            .add("gpt-6-luna", &Usage::Text { input: 0, cached_input: 0, cache_write: 0, output: 3_000_000 });
        assert_eq!(meter.dollars(), 1.7);
        assert!(meter.summary().starts_with("$1.70"));
    }
}
