//! Middleware аутентификации: проверка токена для защищённых маршрутов.
//!
//! Два гейта задают границу доступа недоверенного кода задачи (deny-by-default):
//! - [`require_user_auth`] — только пользовательский токен (обычные маршруты);
//! - [`require_any_auth`] — пользовательский ИЛИ run-scoped (SDK-операции).
//!
//! Run-scoped токен (глава3 §3.2.5) физически не проходит через [`require_user_auth`],
//! поэтому деструктивные пользовательские операции коду задачи недоступны.

use crate::error::ApiError;
use crate::state::AppState;
use axum::extract::{Request, State};
use axum::http::header::AUTHORIZATION;
use axum::middleware::Next;
use axum::response::Response;
use qflow_application::error::AppError;

fn bearer(request: &Request) -> Result<&str, AppError> {
    request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .ok_or(AppError::Unauthorized)
}

/// Пропускает только пользовательский токен; run-scoped → 401. Кладёт
/// [`Claims`] в расширения запроса.
pub async fn require_user_auth(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let claims = state.authenticate.execute(bearer(&request)?).await?;
    if claims.user_id().is_none() {
        return Err(AppError::Unauthorized.into());
    }
    request.extensions_mut().insert(claims);
    Ok(next.run(request).await)
}

/// Пропускает пользовательский или run-scoped токен. Кладёт [`Claims`] в
/// расширения; handler сам различает вид токена по [`Claims::run_scope`].
pub async fn require_any_auth(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let claims = state.authenticate.execute(bearer(&request)?).await?;
    request.extensions_mut().insert(claims);
    Ok(next.run(request).await)
}
