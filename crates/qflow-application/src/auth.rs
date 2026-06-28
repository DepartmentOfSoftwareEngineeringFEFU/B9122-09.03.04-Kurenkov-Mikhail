//! Use-case'ы аутентификации: регистрация, вход, выход и проверка токена.
//!
//! Зависят только от портов (`Arc<dyn _>`) и доменного слоя. Конкретные адаптеры
//! (SQLite/Argon2/JWT) связываются с ними в композиции (`qflow-server`).

use crate::error::AppError;
use crate::ports::{PasswordHasher, TokenDenylist, TokenService, UserRepository};
use qflow_domain::ids::{ProjectId, RunId, UserId};
use qflow_domain::user::{validate_username, User};
use std::sync::Arc;
use std::time::SystemTime;

/// Область действия токена.
///
/// `User` — обычный пользовательский токен (веб/CLI/окно). `Run` — токен,
/// ограниченный контекстом запуска (глава3 §3.2.5): выдаётся недоверенному коду
/// задачи в контейнере, привязан к проекту и идентификатору запуска.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenScope {
    User {
        user_id: UserId,
    },
    Run {
        run_id: RunId,
        project_id: ProjectId,
    },
}

/// Полезная нагрузка проверенного токена.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claims {
    pub jti: String,
    pub expires_at: SystemTime,
    pub scope: TokenScope,
}

impl Claims {
    /// Идентификатор пользователя для пользовательского токена.
    pub fn user_id(&self) -> Option<UserId> {
        match self.scope {
            TokenScope::User { user_id } => Some(user_id),
            TokenScope::Run { .. } => None,
        }
    }

    /// Контекст запуска `(run_id, project_id)` для run-scoped токена.
    pub fn run_scope(&self) -> Option<(RunId, ProjectId)> {
        match self.scope {
            TokenScope::Run { run_id, project_id } => Some((run_id, project_id)),
            TokenScope::User { .. } => None,
        }
    }
}

/// Регистрация пользователя: валидация имени, хеширование пароля, сохранение.
pub struct RegisterUser {
    users: Arc<dyn UserRepository>,
    hasher: Arc<dyn PasswordHasher>,
}

impl RegisterUser {
    pub fn new(users: Arc<dyn UserRepository>, hasher: Arc<dyn PasswordHasher>) -> Self {
        Self { users, hasher }
    }

    pub async fn execute(&self, username: &str, password: &str) -> Result<User, AppError> {
        validate_username(username)?;
        let hash = self.hasher.hash(password)?;
        self.users.create(username, &hash).await
    }
}

/// Вход: проверка учётных данных и выпуск токена.
pub struct Login {
    users: Arc<dyn UserRepository>,
    hasher: Arc<dyn PasswordHasher>,
    tokens: Arc<dyn TokenService>,
}

impl Login {
    pub fn new(
        users: Arc<dyn UserRepository>,
        hasher: Arc<dyn PasswordHasher>,
        tokens: Arc<dyn TokenService>,
    ) -> Self {
        Self {
            users,
            hasher,
            tokens,
        }
    }

    pub async fn execute(&self, username: &str, password: &str) -> Result<String, AppError> {
        let user = self
            .users
            .find_by_username(username)
            .await?
            .ok_or(AppError::Unauthorized)?;
        if !self.hasher.verify(password, &user.password_hash)? {
            return Err(AppError::Unauthorized);
        }
        self.tokens.issue(&user.id)
    }
}

/// Выход: отзыв предъявленного токена (по `jti`) до его истечения.
pub struct Logout {
    denylist: Arc<dyn TokenDenylist>,
}

impl Logout {
    pub fn new(denylist: Arc<dyn TokenDenylist>) -> Self {
        Self { denylist }
    }

    pub async fn execute(&self, claims: &Claims) -> Result<(), AppError> {
        self.denylist.revoke(&claims.jti, claims.expires_at).await
    }
}

/// Проверка токена для защищённых эндпоинтов (используется middleware).
pub struct Authenticate {
    tokens: Arc<dyn TokenService>,
    denylist: Arc<dyn TokenDenylist>,
}

impl Authenticate {
    pub fn new(tokens: Arc<dyn TokenService>, denylist: Arc<dyn TokenDenylist>) -> Self {
        Self { tokens, denylist }
    }

    pub async fn execute(&self, token: &str) -> Result<Claims, AppError> {
        let claims = self.tokens.verify(token)?;
        if self.denylist.is_revoked(&claims.jti).await? {
            return Err(AppError::Unauthorized);
        }
        Ok(claims)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{PasswordHasher, TokenDenylist, TokenService, UserRepository};
    use async_trait::async_trait;
    use std::collections::{HashMap, HashSet};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;
    use std::time::Duration;

    /// Обратимый «хеш»: `hashed:<пароль>` — без криптографии, только для тестов.
    struct FakeHasher;
    impl PasswordHasher for FakeHasher {
        fn hash(&self, password: &str) -> Result<String, AppError> {
            Ok(format!("hashed:{password}"))
        }
        fn verify(&self, password: &str, hash: &str) -> Result<bool, AppError> {
            Ok(hash == format!("hashed:{password}"))
        }
    }

    /// Токен вида `<user_id>:<jti>`; jti — возрастающий счётчик (детерминизм).
    struct FakeTokens {
        counter: AtomicU64,
    }
    impl FakeTokens {
        fn new() -> Self {
            Self {
                counter: AtomicU64::new(1),
            }
        }
    }
    impl TokenService for FakeTokens {
        fn issue(&self, user_id: &UserId) -> Result<String, AppError> {
            let jti = self.counter.fetch_add(1, Ordering::SeqCst);
            Ok(format!("{}:{}", user_id.value(), jti))
        }
        fn issue_run_scoped(
            &self,
            run_id: RunId,
            project_id: ProjectId,
        ) -> Result<String, AppError> {
            let jti = self.counter.fetch_add(1, Ordering::SeqCst);
            Ok(format!(
                "run:{}:{}:{}",
                run_id.value(),
                project_id.value(),
                jti
            ))
        }
        fn verify(&self, token: &str) -> Result<Claims, AppError> {
            let parts: Vec<&str> = token.split(':').collect();
            let (scope, jti) = match parts.as_slice() {
                ["run", run, project, jti] => (
                    TokenScope::Run {
                        run_id: RunId::new(run.parse().map_err(|_| AppError::Unauthorized)?),
                        project_id: ProjectId::new(
                            project.parse().map_err(|_| AppError::Unauthorized)?,
                        ),
                    },
                    jti.to_string(),
                ),
                [uid, jti] => (
                    TokenScope::User {
                        user_id: UserId::new(uid.parse().map_err(|_| AppError::Unauthorized)?),
                    },
                    jti.to_string(),
                ),
                _ => return Err(AppError::Unauthorized),
            };
            Ok(Claims {
                jti,
                expires_at: SystemTime::now() + Duration::from_secs(3600),
                scope,
            })
        }
    }

    #[derive(Default)]
    struct InMemoryUsers {
        rows: Mutex<HashMap<String, User>>,
    }
    #[async_trait]
    impl UserRepository for InMemoryUsers {
        async fn create(&self, username: &str, password_hash: &str) -> Result<User, AppError> {
            let mut rows = self.rows.lock().unwrap();
            if rows.contains_key(username) {
                return Err(AppError::Conflict(format!("username '{username}' занят")));
            }
            let id = UserId::new(rows.len() as i64 + 1);
            let user = User {
                id,
                username: username.to_string(),
                password_hash: password_hash.to_string(),
            };
            rows.insert(username.to_string(), user.clone());
            Ok(user)
        }
        async fn find_by_username(&self, username: &str) -> Result<Option<User>, AppError> {
            Ok(self.rows.lock().unwrap().get(username).cloned())
        }
    }

    #[derive(Default)]
    struct InMemoryDenylist {
        revoked: Mutex<HashSet<String>>,
    }
    #[async_trait]
    impl TokenDenylist for InMemoryDenylist {
        async fn revoke(&self, jti: &str, _expires_at: SystemTime) -> Result<(), AppError> {
            self.revoked.lock().unwrap().insert(jti.to_string());
            Ok(())
        }
        async fn is_revoked(&self, jti: &str) -> Result<bool, AppError> {
            Ok(self.revoked.lock().unwrap().contains(jti))
        }
    }

    fn fixtures() -> (
        Arc<InMemoryUsers>,
        Arc<FakeHasher>,
        Arc<FakeTokens>,
        Arc<InMemoryDenylist>,
    ) {
        (
            Arc::new(InMemoryUsers::default()),
            Arc::new(FakeHasher),
            Arc::new(FakeTokens::new()),
            Arc::new(InMemoryDenylist::default()),
        )
    }

    #[test]
    fn registers_user_with_hashed_password() {
        let (users, hasher, _, _) = fixtures();
        let register = RegisterUser::new(users, hasher);
        let user = pollster::block_on(register.execute("alice", "secret")).unwrap();
        assert_eq!(user.username, "alice");
        assert_eq!(user.password_hash, "hashed:secret");
    }

    #[test]
    fn rejects_duplicate_username() {
        let (users, hasher, _, _) = fixtures();
        let register = RegisterUser::new(users, hasher);
        pollster::block_on(register.execute("alice", "secret")).unwrap();
        let err = pollster::block_on(register.execute("alice", "other")).unwrap_err();
        assert!(matches!(err, AppError::Conflict(_)));
    }

    #[test]
    fn rejects_invalid_username_on_register() {
        let (users, hasher, _, _) = fixtures();
        let register = RegisterUser::new(users, hasher);
        let err = pollster::block_on(register.execute("", "secret")).unwrap_err();
        assert!(matches!(err, AppError::Domain(_)));
    }

    #[test]
    fn login_succeeds_with_correct_password() {
        let (users, hasher, tokens, _) = fixtures();
        let register = RegisterUser::new(users.clone(), hasher.clone());
        pollster::block_on(register.execute("alice", "secret")).unwrap();
        let login = Login::new(users, hasher, tokens);
        let token = pollster::block_on(login.execute("alice", "secret")).unwrap();
        assert!(token.starts_with("1:"));
    }

    #[test]
    fn login_fails_with_wrong_password() {
        let (users, hasher, tokens, _) = fixtures();
        let register = RegisterUser::new(users.clone(), hasher.clone());
        pollster::block_on(register.execute("alice", "secret")).unwrap();
        let login = Login::new(users, hasher, tokens);
        let err = pollster::block_on(login.execute("alice", "wrong")).unwrap_err();
        assert!(matches!(err, AppError::Unauthorized));
    }

    #[test]
    fn login_fails_for_unknown_user() {
        let (users, hasher, tokens, _) = fixtures();
        let login = Login::new(users, hasher, tokens);
        let err = pollster::block_on(login.execute("ghost", "secret")).unwrap_err();
        assert!(matches!(err, AppError::Unauthorized));
    }

    #[test]
    fn authenticate_accepts_fresh_token() {
        let (_, _, tokens, denylist) = fixtures();
        let token = tokens.issue(&UserId::new(7)).unwrap();
        let auth = Authenticate::new(tokens, denylist);
        let claims = pollster::block_on(auth.execute(&token)).unwrap();
        assert_eq!(claims.user_id(), Some(UserId::new(7)));
    }

    #[test]
    fn authenticate_rejects_revoked_token() {
        let (users, hasher, tokens, denylist) = fixtures();
        let register = RegisterUser::new(users.clone(), hasher.clone());
        pollster::block_on(register.execute("alice", "secret")).unwrap();
        let login = Login::new(users, hasher, tokens.clone());
        let token = pollster::block_on(login.execute("alice", "secret")).unwrap();

        let claims = tokens.verify(&token).unwrap();
        let logout = Logout::new(denylist.clone());
        pollster::block_on(logout.execute(&claims)).unwrap();

        let auth = Authenticate::new(tokens, denylist);
        let err = pollster::block_on(auth.execute(&token)).unwrap_err();
        assert!(matches!(err, AppError::Unauthorized));
    }
}
