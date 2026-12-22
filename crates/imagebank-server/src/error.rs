use std::fmt::Display;

use axum::Json;
use std::error::Error as StdError;
use std::io::{self, ErrorKind};

use axum::extract::multipart::{MultipartError, MultipartRejection};
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::http::{HeaderValue, StatusCode, header::CONNECTION, header::RETRY_AFTER};
use axum::response::{IntoResponse, Response};
use imagebank_core::{BankError, Report, UnsupportedImage};
use serde::Serialize;
use thiserror::Error;
use tokio::task::JoinError;

use crate::field_path::FieldPath;
use crate::progress::BodyBudgetExceeded;

#[derive(Debug, Error)]
pub(crate) enum ApiError {
    #[error(transparent)]
    Bank(#[from] BankError),
    #[error("{reason}")]
    Invalid { reason: String },
    #[error("the body does not fit the request{field}")]
    Malformed { detail: String, field: FieldPath },
    #[error("the body is over the size limit")]
    TooLarge,
    #[error("the Host header is not this server's address")]
    MisdirectedHost,
    #[error("the Origin header is not this server's address")]
    ForeignOrigin,
    #[error("the request comes from another site, the browser marked it cross-site or same-site")]
    CrossSite,
    #[error("writes need a non-empty x-imagebank-client header")]
    ClientHeaderRequired,
    #[error("the worker running the request stopped")]
    Worker(#[from] JoinError),
    #[error("the server is at capacity, retry in 10 seconds")]
    Saturated,
    #[error("the server is at capacity, retry in 10 seconds")]
    BodyBudget,
    #[error("the upload stopped arriving, send it again")]
    Stalled,
}

impl ApiError {
    pub(crate) fn invalid(reason: impl Display) -> Self {
        Self::Invalid {
            reason: reason.to_string(),
        }
    }

    pub(crate) fn malformed(detail: impl Display) -> Self {
        Self::Malformed {
            detail: detail.to_string(),
            field: FieldPath::default(),
        }
    }

    pub(crate) fn misfit(error: &(dyn StdError + 'static)) -> Self {
        Self::Malformed {
            detail: error.to_string(),
            field: FieldPath::blamed_by(error),
        }
    }

    fn status(&self) -> (StatusCode, &'static str) {
        match self {
            Self::Bank(error) => bank_status(error),
            Self::Invalid { .. } | Self::Malformed { .. } => (StatusCode::BAD_REQUEST, "invalid"),
            Self::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "too_large"),
            Self::MisdirectedHost => (StatusCode::MISDIRECTED_REQUEST, "misdirected"),
            Self::ForeignOrigin => (StatusCode::FORBIDDEN, "forbidden_origin"),
            Self::CrossSite => (StatusCode::FORBIDDEN, "cross_site"),
            Self::ClientHeaderRequired => (StatusCode::FORBIDDEN, "client_header_required"),
            Self::Worker(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
            Self::Saturated | Self::BodyBudget => (StatusCode::SERVICE_UNAVAILABLE, "busy"),
            Self::Stalled => (StatusCode::REQUEST_TIMEOUT, "stalled"),
        }
    }
}

fn bank_status(error: &BankError) -> (StatusCode, &'static str) {
    match error {
        BankError::Name(_) | BankError::Hash(_) | BankError::Input(_) => (StatusCode::BAD_REQUEST, "invalid"),
        BankError::Image(UnsupportedImage::TooLarge { .. }) => (StatusCode::PAYLOAD_TOO_LARGE, "too_large"),
        BankError::Image(
            UnsupportedImage::Format
            | UnsupportedImage::Header
            | UnsupportedImage::Dimensions(_)
            | UnsupportedImage::ZeroSize { .. }
            | UnsupportedImage::TooManyPixels { .. }
            | UnsupportedImage::Structure { .. },
        ) => (StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_image"),
        BankError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
        BankError::Conflict { .. } | BankError::Confusable { .. } => (StatusCode::CONFLICT, "conflict"),
        BankError::Busy(_) | BankError::Held { .. } => (StatusCode::SERVICE_UNAVAILABLE, "busy"),
        BankError::Io { .. }
        | BankError::Refused { .. }
        | BankError::Integrity { .. }
        | BankError::Database { .. }
        | BankError::Migration { .. }
        | BankError::Corrupt { .. } => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
    }
}

#[derive(Serialize)]
struct ErrorBody {
    error: ErrorDetail,
}

#[derive(Serialize)]
struct ErrorDetail {
    code: &'static str,
    message: String,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = self.status();
        let retry = matches!(self, Self::Saturated | Self::BodyBudget);
        let message = if status.is_server_error() && !retry {
            tracing::error!(error = %Report(&self), detail = ?self, "request failed");
            "the server failed, its log has the cause".to_owned()
        } else {
            if let Self::Malformed { detail, .. } = &self {
                tracing::debug!(%detail, "request body rejected");
            }
            self.to_string()
        };
        let body = ErrorBody {
            error: ErrorDetail { code, message },
        };
        let mut response = (status, Json(body)).into_response();
        if retry {
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from_static("10"));
        }
        if matches!(self, Self::BodyBudget | Self::Stalled) {
            response
                .headers_mut()
                .insert(CONNECTION, HeaderValue::from_static("close"));
        }
        response
    }
}

impl From<MultipartError> for ApiError {
    fn from(error: MultipartError) -> Self {
        if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
            Self::TooLarge
        } else if over_budget(&error) {
            Self::BodyBudget
        } else if timed_out(&error) {
            Self::Stalled
        } else {
            Self::malformed(error.body_text())
        }
    }
}

impl From<MultipartRejection> for ApiError {
    fn from(rejection: MultipartRejection) -> Self {
        Self::malformed(rejection.body_text())
    }
}

impl From<JsonRejection> for ApiError {
    fn from(rejection: JsonRejection) -> Self {
        if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            Self::TooLarge
        } else if over_budget(&rejection) {
            Self::BodyBudget
        } else if timed_out(&rejection) {
            Self::Stalled
        } else {
            Self::misfit(&rejection)
        }
    }
}

impl From<QueryRejection> for ApiError {
    fn from(rejection: QueryRejection) -> Self {
        Self::malformed(rejection.body_text())
    }
}

impl From<PathRejection> for ApiError {
    fn from(rejection: PathRejection) -> Self {
        Self::malformed(rejection.body_text())
    }
}

fn timed_out(error: &(dyn StdError + 'static)) -> bool {
    caused_by(error, |cause| {
        cause
            .downcast_ref::<io::Error>()
            .is_some_and(|source| source.kind() == ErrorKind::TimedOut)
    })
}

fn over_budget(error: &(dyn StdError + 'static)) -> bool {
    caused_by(error, <dyn StdError + 'static>::is::<BodyBudgetExceeded>)
}

fn caused_by(error: &(dyn StdError + 'static), is_cause: impl Fn(&(dyn StdError + 'static)) -> bool) -> bool {
    let mut current = Some(error);
    while let Some(cause) = current {
        if is_cause(cause) {
            return true;
        }
        current = cause.source();
    }
    false
}

#[cfg(test)]
mod tests {
    use std::str;

    use axum::body::to_bytes;
    use axum::response::IntoResponse;
    use imagebank_test_support::{ErrorSamples, HostText};

    use super::ApiError;

    #[tokio::test]
    async fn no_error_response_carries_a_host_path_or_os_text() {
        for error in ErrorSamples::build().unwrap().into_errors() {
            let body = to_bytes(ApiError::Bank(error).into_response().into_body(), usize::MAX)
                .await
                .unwrap();
            let text = str::from_utf8(&body).unwrap();
            assert_eq!(
                HostText::leaked_in(text),
                None,
                "an HTTP error body leaks: {text}"
            );
        }
    }
}
