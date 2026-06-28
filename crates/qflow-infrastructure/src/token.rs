//! Адаптер JWT-токенов (порт [`TokenService`]).

use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use qflow_application::auth::{Claims, TokenScope};
use qflow_application::error::AppError;
use qflow_application::ports::{Clock, TokenService};
use qflow_domain::ids::{ProjectId, RunId, UserId};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};
use uuid::Uuid;

/// Сериализуемое содержимое JWT. `scope` различает пользовательский токен
/// (`sub` = user_id) и run-scoped токен (`run_id` + `project_id`).
#[derive(Debug, Serialize, Deserialize)]
struct JwtClaims {
    jti: String,
    exp: u64,
    scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sub: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    run_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project_id: Option<i64>,
}

/// Выпуск и проверка пользовательских JWT с заданным сроком жизни.
pub struct JwtTokenService {
    encoding: EncodingKey,
    decoding: DecodingKey,
    ttl: Duration,
    clock: Arc<dyn Clock>,
}

impl JwtTokenService {
    pub fn new(secret: &[u8], ttl: Duration, clock: Arc<dyn Clock>) -> Self {
        Self {
            encoding: EncodingKey::from_secret(secret),
            decoding: DecodingKey::from_secret(secret),
            ttl,
            clock,
        }
    }
}

impl JwtTokenService {
    fn exp(&self) -> Result<u64, AppError> {
        (self.clock.now() + self.ttl)
            .duration_since(UNIX_EPOCH)
            .map_err(|e| AppError::Port(e.to_string()))
            .map(|d| d.as_secs())
    }

    fn encode_claims(&self, claims: &JwtClaims) -> Result<String, AppError> {
        encode(&Header::default(), claims, &self.encoding)
            .map_err(|e| AppError::Port(e.to_string()))
    }
}

impl TokenService for JwtTokenService {
    fn issue(&self, user_id: &UserId) -> Result<String, AppError> {
        self.encode_claims(&JwtClaims {
            jti: Uuid::new_v4().to_string(),
            exp: self.exp()?,
            scope: "user".to_string(),
            sub: Some(user_id.value()),
            run_id: None,
            project_id: None,
        })
    }

    fn issue_run_scoped(&self, run_id: RunId, project_id: ProjectId) -> Result<String, AppError> {
        self.encode_claims(&JwtClaims {
            jti: Uuid::new_v4().to_string(),
            exp: self.exp()?,
            scope: "run".to_string(),
            sub: None,
            run_id: Some(run_id.value()),
            project_id: Some(project_id.value()),
        })
    }

    fn verify(&self, token: &str) -> Result<Claims, AppError> {
        let data = decode::<JwtClaims>(token, &self.decoding, &Validation::default())
            .map_err(|_| AppError::Unauthorized)?;
        let c = data.claims;
        let scope = match c.scope.as_str() {
            "user" => TokenScope::User {
                user_id: UserId::new(c.sub.ok_or(AppError::Unauthorized)?),
            },
            "run" => TokenScope::Run {
                run_id: RunId::new(c.run_id.ok_or(AppError::Unauthorized)?),
                project_id: ProjectId::new(c.project_id.ok_or(AppError::Unauthorized)?),
            },
            _ => return Err(AppError::Unauthorized),
        };
        Ok(Claims {
            jti: c.jti,
            expires_at: UNIX_EPOCH + Duration::from_secs(c.exp),
            scope,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qflow_application::ports::Clock;
    use std::time::SystemTime;

    struct FixedClock(SystemTime);
    impl Clock for FixedClock {
        fn now(&self) -> SystemTime {
            self.0
        }
    }

    fn service(ttl: Duration, now: SystemTime) -> JwtTokenService {
        JwtTokenService::new(b"test-secret", ttl, Arc::new(FixedClock(now)))
    }

    #[test]
    fn round_trips_claims() {
        let svc = service(Duration::from_secs(3600), SystemTime::now());
        let token = svc.issue(&UserId::new(42)).unwrap();
        let claims = svc.verify(&token).unwrap();
        assert_eq!(claims.user_id(), Some(UserId::new(42)));
        assert_eq!(claims.run_scope(), None);
        assert!(!claims.jti.is_empty());
    }

    #[test]
    fn round_trips_run_scoped_claims() {
        let svc = service(Duration::from_secs(3600), SystemTime::now());
        let token = svc
            .issue_run_scoped(RunId::new(7), ProjectId::new(3))
            .unwrap();
        let claims = svc.verify(&token).unwrap();
        assert_eq!(claims.run_scope(), Some((RunId::new(7), ProjectId::new(3))));
        assert_eq!(claims.user_id(), None);
    }

    #[test]
    fn rejects_expired_token() {
        // Часы далеко в прошлом + нулевой TTL ⇒ exp давно истёк.
        let past = UNIX_EPOCH + Duration::from_secs(1000);
        let svc = service(Duration::from_secs(0), past);
        let token = svc.issue(&UserId::new(1)).unwrap();
        assert!(matches!(svc.verify(&token), Err(AppError::Unauthorized)));
    }

    #[test]
    fn rejects_token_signed_with_other_secret() {
        let token = service(Duration::from_secs(3600), SystemTime::now())
            .issue(&UserId::new(1))
            .unwrap();
        let other = JwtTokenService::new(
            b"different-secret",
            Duration::from_secs(3600),
            Arc::new(FixedClock(SystemTime::now())),
        );
        assert!(matches!(other.verify(&token), Err(AppError::Unauthorized)));
    }
}
