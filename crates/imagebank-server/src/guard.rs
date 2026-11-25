use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::HeaderName;
use axum::http::header::{HOST, ORIGIN};
use axum::http::{HeaderMap, HeaderValue, Method, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::error::ApiError;

pub(crate) const CLIENT_HEADER: &str = "x-imagebank-client";

const LOOPBACK_NAMES: [&str; 3] = ["127.0.0.1", "localhost", "[::1]"];
const SEC_FETCH_SITE: HeaderName = HeaderName::from_static("sec-fetch-site");

#[derive(Debug)]
pub(crate) struct Guard {
    hosts: Vec<String>,
    origins: Vec<String>,
}

impl Guard {
    pub(crate) fn loopback(port: u16) -> Self {
        Self {
            hosts: LOOPBACK_NAMES
                .iter()
                .map(|name| format!("{name}:{port}"))
                .collect(),
            origins: LOOPBACK_NAMES
                .iter()
                .map(|name| format!("http://{name}:{port}"))
                .collect(),
        }
    }

    fn check(&self, method: &Method, uri: &Uri, headers: &HeaderMap) -> Result<(), ApiError> {
        if headers.get_all(HOST).iter().count() > 1 {
            return Err(ApiError::invalid("the request has more than one Host header"));
        }
        if !admits(&self.hosts, headers.get(HOST)) || !self.allows_authority(uri) {
            return Err(ApiError::MisdirectedHost);
        }
        if headers.contains_key(ORIGIN) && !admits(&self.origins, headers.get(ORIGIN)) {
            return Err(ApiError::ForeignOrigin);
        }
        if from_another_site(headers) {
            return Err(ApiError::CrossSite);
        }
        if is_write(method) && !names_its_client(headers) {
            return Err(ApiError::ClientHeaderRequired);
        }
        Ok(())
    }

    fn allows_authority(&self, uri: &Uri) -> bool {
        uri.authority()
            .is_none_or(|authority| self.hosts.iter().any(|host| host == authority.as_str()))
    }
}

fn admits(allowed: &[String], value: Option<&HeaderValue>) -> bool {
    value
        .and_then(|value| value.to_str().ok())
        .is_some_and(|text| allowed.iter().any(|candidate| candidate == text))
}

fn from_another_site(headers: &HeaderMap) -> bool {
    headers
        .get(SEC_FETCH_SITE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|site| matches!(site, "cross-site" | "same-site"))
}

fn is_write(method: &Method) -> bool {
    *method != Method::GET && *method != Method::HEAD
}

fn names_its_client(headers: &HeaderMap) -> bool {
    headers
        .get(CLIENT_HEADER)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|text| !text.trim().is_empty())
}

pub(crate) async fn enforce(State(guard): State<Arc<Guard>>, request: Request, next: Next) -> Response {
    match guard.check(request.method(), request.uri(), request.headers()) {
        Ok(()) => next.run(request).await,
        Err(error) => error.into_response(),
    }
}
