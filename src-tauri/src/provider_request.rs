//! Bounded retries for buffered transcription and post-processing requests.
use chrono::{DateTime, Utc};
use reqwest::{header::RETRY_AFTER, RequestBuilder, Response, StatusCode};
use serde_json::Value;
use std::time::Duration;

const BACKOFF: [u64; 2] = [1, 2];
const MAX_WAIT: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub struct RequestError {
    status: Option<StatusCode>,
    pub detail: String,
}

impl From<String> for RequestError {
    fn from(detail: String) -> Self {
        Self {
            status: None,
            detail,
        }
    }
}

impl RequestError {
    /// Only a rejected request format warrants another request with different fields.
    pub fn format_rejected(&self) -> bool {
        matches!(
            self.status,
            Some(StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY)
        )
    }
}

fn retry_after(header: Option<&str>, body: &Value) -> Option<Duration> {
    let header = header.and_then(|s| {
        s.parse::<u64>().ok().map(Duration::from_secs).or_else(|| {
            let time = DateTime::parse_from_rfc2822(s).ok()?;
            Some((time.to_utc() - Utc::now()).to_std().unwrap_or_default())
        })
    });
    let metadata = body
        .pointer("/error/metadata/retry_after_seconds")
        .and_then(|v| {
            let seconds = v.as_f64().or_else(|| v.as_str()?.parse().ok())?;
            Duration::try_from_secs_f64(seconds).ok()
        });
    header.max(metadata)
}

/// Reuse the serialized body, including large audio buffers. Dropping this
/// future during backoff cancels the next attempt as well.
pub async fn send(request: RequestBuilder) -> Result<Response, RequestError> {
    let (client, request) = request.build_split();
    let request = request
        .map_err(|err| crate::llm_client::report_reqwest_error("Invalid provider request", &err))?;
    let mut delays = BACKOFF.into_iter();
    loop {
        let attempt = request
            .try_clone()
            .ok_or_else(|| "Invalid provider request".to_owned())?;
        let (error, retryable, wait) = match client.execute(attempt).await {
            Ok(response) if response.status().is_success() => return Ok(response),
            Ok(response) => {
                let status = response.status();
                let header = response.headers().get(RETRY_AFTER).cloned();
                let body = response.json::<Value>().await.unwrap_or_default();
                let wait = retry_after(header.as_ref().and_then(|v| v.to_str().ok()), &body);
                // Show a short provider message without dumping the entire error response.
                let message = body
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .map(|s| s.chars().take(240).collect::<String>());
                let detail = match message {
                    Some(message) => format!("{status}: {message}"),
                    None => status.to_string(),
                };
                let retryable = matches!(status.as_u16(), 408 | 429 | 500 | 502 | 503 | 504);
                (
                    RequestError {
                        status: Some(status),
                        detail,
                    },
                    retryable,
                    wait,
                )
            }
            Err(err) => {
                let retryable = err.is_connect()
                    || err.is_timeout()
                    || (err.is_request() && !err.is_builder() && !err.is_redirect());
                let detail = crate::llm_client::report_reqwest_error("HTTP request failed", &err);
                (RequestError::from(detail), retryable, None)
            }
        };
        let Some(delay) = delays.next().filter(|_| retryable) else {
            return Err(error);
        };
        let delay = wait.unwrap_or(Duration::from_secs(delay));
        // Never retry earlier than requested, or hold dictation open for a long quota reset.
        if delay > MAX_WAIT {
            return Err(error);
        }
        log::warn!(
            "Provider request failed ({:?}), retrying in {delay:?}",
            error.status
        );
        tokio::time::sleep(delay).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn retry_delay_respects_both_openrouter_metadata_and_http_headers() {
        let body = json!({"error":{"metadata":{"retry_after_seconds":1}}});
        assert_eq!(retry_after(None, &body), Some(Duration::from_secs(1)));
        assert_eq!(retry_after(Some("0"), &body), Some(Duration::from_secs(1)));
        assert_eq!(retry_after(Some("3"), &body), Some(Duration::from_secs(3)));
        assert_eq!(retry_after(Some("bad"), &Value::Null), None);
        assert_eq!(
            retry_after(Some("Wed, 21 Oct 2015 07:28:00 GMT"), &Value::Null),
            Some(Duration::ZERO)
        );
    }
}
