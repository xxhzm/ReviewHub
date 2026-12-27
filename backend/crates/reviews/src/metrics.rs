//! Per-run measurements, independent of model-generated content.
use super::*;
use serde_json::value::RawValue;
use std::time::{Duration, Instant};

pub const CURRENCIES: &[&str] = &[
    "CNY", "USD", "EUR", "GBP", "JPY", "HKD", "TWD", "SGD", "KRW", "INR", "CHF", "CAD", "AUD",
    "NZD", "BRL", "MXN", "ZAR", "SEK", "NOK", "DKK", "PLN",
];

/// Preserve decimal precision from the wire until PostgreSQL sums as NUMERIC.
#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
struct Charge {
    currency: String,
    amount: String,
}

fn charge(bytes: &[u8]) -> Option<Charge> {
    // Only the outer, transport-controlled usage object is a billing source.
    // Reject duplicate fields. Do not deserialize amounts through f64.
    #[derive(Deserialize)]
    struct Envelope<'a> {
        #[serde(borrow)]
        usage: Bill<'a>,
    }
    #[derive(Deserialize)]
    struct Bill<'a> {
        currency: &'a str,
        cost: &'a RawValue,
    }
    let bill = serde_json::from_slice::<Envelope>(bytes).ok()?.usage;
    if !CURRENCIES.contains(&bill.currency) {
        return None;
    }
    let raw = bill.cost.get();
    let amount = if raw.starts_with('"') {
        serde_json::from_str::<&str>(raw).ok()?
    } else {
        raw
    };
    let (integer, fraction) = amount.split_once('.').unwrap_or((amount, ""));
    if !(1..=12).contains(&integer.len())
        || integer.len() > 1 && integer.starts_with('0')
        || !integer.bytes().all(|c| c.is_ascii_digit())
        || amount.ends_with('.')
        || fraction.len() > 12
        || !fraction.bytes().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    Some(Charge {
        currency: bill.currency.to_owned(),
        amount: amount.to_owned(),
    })
}

#[derive(Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub queue_wait_ms: Option<u64>,
    review_duration_ms: Option<u64>,
    model_duration_ms: Option<u64>,
    model_calls: u64,
    model_costs: Vec<Charge>,
    total_tokens: Option<u64>,
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
    // Existing clients use attempts for HTTP format retries.
    attempts: u64,
    pub worker_attempt: Option<i32>,
}

fn add(a: &mut Option<u64>, b: Option<u64>) {
    if let Some(v) = b {
        *a = Some(a.unwrap_or_default().saturating_add(v))
    }
}

impl Usage {
    /// Accumulate completed evaluations even when the worker must retry a
    /// subsequent snapshot check. The PG lease fences publication by attempt.
    pub fn record(&mut self, attempt: i32, mut next: Self) {
        if self.worker_attempt.is_some_and(|n| n >= attempt) {
            return;
        }
        self.worker_attempt = Some(attempt);
        add(&mut self.review_duration_ms, next.review_duration_ms);
        add(&mut self.model_duration_ms, next.model_duration_ms);
        add(&mut self.total_tokens, next.total_tokens);
        add(&mut self.prompt_tokens, next.prompt_tokens);
        add(&mut self.completion_tokens, next.completion_tokens);
        self.model_calls = self.model_calls.saturating_add(next.model_calls);
        self.attempts = self.model_calls;
        self.model_costs.append(&mut next.model_costs);
    }
}

/// Owned by the caller of timeout(), so cancellation cannot drop measurements
/// for the in-flight request or for an earlier malformed response.
#[derive(Default)]
pub struct Meter {
    usage: Usage,
    started: Option<Instant>,
    elapsed: Duration,
}
impl Meter {
    pub fn start(&mut self) {
        self.started = Some(Instant::now());
        self.usage.model_calls += 1;
    }
    pub fn stop(&mut self) {
        if let Some(start) = self.started.take() {
            self.elapsed += start.elapsed()
        }
    }
    pub fn response(&mut self, bytes: &[u8]) -> Option<Value> {
        self.stop();
        let response: Value = serde_json::from_slice(bytes).ok()?;
        let usage = &response["usage"];
        add(
            &mut self.usage.total_tokens,
            usage["total_tokens"].as_u64().map(|n| n.min(10_000_000)),
        );
        add(
            &mut self.usage.prompt_tokens,
            usage["prompt_tokens"].as_u64().map(|n| n.min(10_000_000)),
        );
        add(
            &mut self.usage.completion_tokens,
            usage["completion_tokens"]
                .as_u64()
                .map(|n| n.min(10_000_000)),
        );
        if let Some(c) = charge(bytes) {
            self.usage.model_costs.push(c)
        }
        Some(response)
    }
    pub fn finish(mut self, review: Duration) -> Usage {
        self.stop();
        self.usage.review_duration_ms = Some(review.as_millis() as u64);
        self.usage.attempts = self.usage.model_calls;
        if self.usage.model_calls > 0 {
            self.usage.model_duration_ms = Some(self.elapsed.as_millis() as u64);
        }
        self.usage
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_amount_and_supported_currency_only() {
        let wire = br#"{"usage":{"currency":"USD","cost":123456789012.123456789012}}"#;
        assert_eq!(charge(wire).unwrap().amount, "123456789012.123456789012");
        let free = br#"{"usage":{"currency":"CNY","cost":"0.000"}}"#;
        assert_eq!(charge(free).unwrap().amount, "0.000");
        for invalid in [
            r#"{"cost":1}"#,
            r#"{"currency":"USD"}"#,
            r#"{"cost":0,"currency":"XXX"}"#,
            r#"{"cost":0.1,"currency":"uSd"}"#,
            r#"{"currency":"EUR","cost":-0.1}"#,
            r#"{"cost":true,"currency":"EUR"}"#,
            r#"{"cost":"NaN","currency":"GBP"}"#,
            r#"{"cost":"0.","currency":"USD"}"#,
            r#"{"cost":" 1.1","currency":"USD"}"#,
            r#"{"cost":1,"cost":2,"currency":"USD"}"#,
            r#"{"cost":"0.0000000000001","currency":"USD"}"#,
        ] {
            assert!(charge(format!(r#"{{"usage":{invalid}}}"#).as_bytes()).is_none());
        }
        assert!(
            charge(
                br#"{"choices":[{"message":{"content":{"usage":{"cost":5,"currency":"USD"}}}}]}"#
            )
            .is_none()
        );
    }

    #[test]
    fn attempts_preserve_charges_and_do_not_invent_missing_costs() {
        let mut m = Meter::default();
        m.start();
        m.response(br#"{"usage":{"cost":"0.004","currency":"USD","total_tokens":7}}"#);
        m.start();
        m.response(br#"{"usage":{"cost":1,"currency":"CNY","total_tokens":5}}"#);
        m.start(); // cancelled request
        let mut all = Usage {
            queue_wait_ms: Some(13),
            ..Usage::default()
        };
        all.record(1, m.finish(Duration::from_millis(25)));
        all.record(1, Meter::default().finish(Duration::from_millis(40)));
        all.record(2, Meter::default().finish(Duration::from_millis(11)));
        assert_eq!(all.queue_wait_ms, Some(13));
        assert_eq!(all.review_duration_ms, Some(36));
        assert_eq!(all.model_calls, 3);
        assert_eq!(all.model_costs.len(), 2);
        assert_eq!(all.total_tokens, Some(12));
        assert!(all.model_duration_ms.is_some());
        let offline = Meter::default().finish(Duration::from_millis(4));
        assert_eq!(offline.model_calls, 0);
        assert_eq!(offline.model_duration_ms, None);
        assert!(offline.model_costs.is_empty());
    }

    #[test]
    fn worker_retry_reloads_saved_measurements_without_counting_redelivery() {
        let mut usage: Usage = serde_json::from_value(json!({"queue_wait_ms":32})).unwrap();
        for attempt in [1, 1, 2] {
            let mut m = Meter::default();
            m.start();
            m.response(br#"{"usage":{"cost":"0.0001","currency":"CNY","total_tokens":17}}"#);
            usage.record(attempt, m.finish(Duration::from_millis(9)));
            usage = serde_json::from_value(json!(usage)).unwrap();
        }
        assert_eq!(usage.queue_wait_ms, Some(32));
        assert_eq!(usage.review_duration_ms, Some(18));
        assert_eq!(usage.model_calls, 2);
        assert_eq!(usage.model_costs.len(), 2);
        assert_eq!(usage.total_tokens, Some(34));
    }
}
