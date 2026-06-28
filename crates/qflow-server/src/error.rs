//! Преобразование ошибок прикладного слоя в HTTP-ответы.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use qflow_api_types::ErrorBody;
use qflow_application::error::AppError;

/// Обёртка над [`AppError`] для реализации [`IntoResponse`] (orphan rule).
pub struct ApiError(pub AppError);

impl From<AppError> for ApiError {
    fn from(error: AppError) -> Self {
        Self(error)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = match &self.0 {
            AppError::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
            AppError::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
            AppError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
            AppError::Domain(_) => (StatusCode::BAD_REQUEST, "invalid"),
            AppError::InvalidConfig(_) => (StatusCode::UNPROCESSABLE_ENTITY, "invalid_config"),
            AppError::Port(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        };
        let body = ErrorBody {
            code: code.to_string(),
            message: self.0.to_string(),
        };
        (status, Json(body)).into_response()
    }
}
