//! Pooled HTTP and JSON for worker commands. Enable the `http` feature.
//!
//! Build this client outside the render loop and clone it into requests.
//! Blocking I/O runs on the calling thread. In an async runtime use a
//! blocking worker for client construction, use and final drop.

use crate::{
    DataError,
    storage::{DEFAULT_LIMIT, bounded_read},
};
use reqwest::{
    StatusCode,
    blocking::{Client, RequestBuilder, Response},
    header::{CONTENT_TYPE, ETAG, HeaderValue, IF_NONE_MATCH},
};
use serde::{Serialize, de::DeserializeOwned};
use std::{io::BufReader, time::Duration};

impl From<reqwest::Error> for DataError {
    fn from(error: reqwest::Error) -> Self {
        Self::Http(error.without_url())
    }
}

/// Result of HTTP revalidation with an optional entity tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Revalidated<T> {
    /// 304. Preserve the existing local value.
    Unchanged,
    /// Replace the existing value and its optional validator.
    Modified {
        /// New value.
        value: T,
        /// Value to send as `If-None-Match` next time.
        tag: Option<String>,
    },
}

/// Shared connection pool with bounded response bodies. Customize requests
/// with [`Self::client`] and pass them back to [`Self::send_json`] to retain
/// the same response checks.
#[derive(Debug, Clone)]
pub struct HttpClient {
    client: Client,
    limit: usize,
}

impl HttpClient {
    /// Construct a client with a per-request deadline including reading the body.
    pub fn new(timeout: Duration) -> Result<Self, DataError> {
        Ok(Self::from_client(
            Client::builder()
                .connect_timeout(timeout.min(Duration::from_secs(10)))
                .timeout(timeout)
                .build()?,
        ))
    }
    /// Use a custom connection pool with its own timeout and redirect policy.
    #[must_use]
    pub fn from_client(client: Client) -> Self {
        Self {
            client,
            limit: DEFAULT_LIMIT,
        }
    }
    /// Bound the bytes read from each body or submitted by [`Self::put_json`].
    #[must_use]
    pub fn with_limit(mut self, bytes: usize) -> Self {
        self.limit = bytes;
        self
    }
    /// Construct custom requests including authentication and query parameters.
    #[must_use]
    pub fn client(&self) -> &Client {
        &self.client
    }

    /// GET a binary or text document.
    pub fn get(&self, url: &str) -> Result<Vec<u8>, DataError> {
        self.body(self.client.get(url).send()?)
    }

    /// Read an NDJSON response incrementally. The client limit covers the
    /// entire response, even with chunked transfer encoding. The additional
    /// record limit bounds each individual line. Use on a blocking worker.
    pub fn get_json_lines(
        &self,
        url: &str,
        max_line: usize,
    ) -> Result<crate::JsonLines<BufReader<Response>>, DataError> {
        let response = self.client.get(url).send()?;
        self.check(&response)?;
        Ok(crate::JsonLines::new(BufReader::new(response), max_line).with_total_limit(self.limit))
    }
    /// GET and decode JSON.
    pub fn get_json<T: DeserializeOwned>(&self, url: &str) -> Result<T, DataError> {
        self.send_json(self.client.get(url))
    }
    /// Conditional GET. A server returning 304 without a validator is an error.
    pub fn get_if_changed<T: DeserializeOwned>(
        &self,
        url: &str,
        tag: Option<&str>,
    ) -> Result<Revalidated<T>, DataError> {
        let mut request = self.client.get(url);
        if let Some(tag) = tag {
            request = request.header(
                IF_NONE_MATCH,
                HeaderValue::from_str(tag).map_err(|_| DataError::InvalidTag)?,
            );
        }
        let response = request.send()?;
        if tag.is_some() && response.status() == StatusCode::NOT_MODIFIED {
            return Ok(Revalidated::Unchanged);
        }
        let tag = response
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        Ok(Revalidated::Modified {
            value: serde_json::from_slice(&self.body(response)?)?,
            tag,
        })
    }
    /// PUT a bounded JSON body and decode the canonical value returned by the server.
    pub fn put_json<T: Serialize + ?Sized, R: DeserializeOwned>(
        &self,
        url: &str,
        value: &T,
    ) -> Result<R, DataError> {
        let body = crate::storage::encode_json(value, self.limit)?;
        self.send_json(
            self.client
                .put(url)
                .header(CONTENT_TYPE, "application/json")
                .body(body),
        )
    }
    /// Send a request, check for success and decode bounded JSON.
    pub fn send_json<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T, DataError> {
        Ok(serde_json::from_slice(&self.body(request.send()?)?)?)
    }
    fn check(&self, response: &Response) -> Result<(), DataError> {
        if !response.status().is_success() {
            return Err(DataError::Status(response.status().as_u16()));
        }
        if response
            .content_length()
            .is_some_and(|len| len > self.limit as u64)
        {
            return Err(DataError::TooLarge { limit: self.limit });
        }
        Ok(())
    }
    fn body(&self, response: Response) -> Result<Vec<u8>, DataError> {
        self.check(&response)?;
        bounded_read(response, self.limit)
    }
}

impl DataError {
    /// A conservative retry predicate for idempotent requests.
    #[must_use]
    pub fn transient_http(&self) -> bool {
        match self {
            Self::Status(408 | 429 | 500 | 502 | 503 | 504) => true,
            Self::Http(error) => error.is_timeout() || error.is_connect(),
            _ => false,
        }
    }
}
