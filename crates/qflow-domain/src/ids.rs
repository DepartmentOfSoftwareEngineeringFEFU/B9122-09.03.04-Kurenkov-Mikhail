//! Идентификаторы и простые value-объекты доменного слоя.

/// Идентификатор пользователя (присваивается хранилищем).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UserId(i64);

impl UserId {
    pub fn new(value: i64) -> Self {
        Self(value)
    }

    pub fn value(self) -> i64 {
        self.0
    }
}

/// Идентификатор проекта (присваивается хранилищем).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProjectId(i64);

impl ProjectId {
    pub fn new(value: i64) -> Self {
        Self(value)
    }

    pub fn value(self) -> i64 {
        self.0
    }
}

/// Идентификатор подключённого репозитория (присваивается хранилищем).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RepoId(i64);

impl RepoId {
    pub fn new(value: i64) -> Self {
        Self(value)
    }

    pub fn value(self) -> i64 {
        self.0
    }
}

/// Идентификатор задачи (присваивается хранилищем).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TaskId(i64);

impl TaskId {
    pub fn new(value: i64) -> Self {
        Self(value)
    }

    pub fn value(self) -> i64 {
        self.0
    }
}

/// Идентификатор артефакта (присваивается хранилищем).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ArtifactId(i64);

impl ArtifactId {
    pub fn new(value: i64) -> Self {
        Self(value)
    }

    pub fn value(self) -> i64 {
        self.0
    }
}

/// Идентификатор версии артефакта (присваивается хранилищем).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VersionId(i64);

impl VersionId {
    pub fn new(value: i64) -> Self {
        Self(value)
    }

    pub fn value(self) -> i64 {
        self.0
    }
}

/// Идентификатор образа (присваивается хранилищем).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImageId(i64);

impl ImageId {
    pub fn new(value: i64) -> Self {
        Self(value)
    }

    pub fn value(self) -> i64 {
        self.0
    }
}

/// Идентификатор запуска задачи (присваивается хранилищем).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RunId(i64);

impl RunId {
    pub fn new(value: i64) -> Self {
        Self(value)
    }

    pub fn value(self) -> i64 {
        self.0
    }
}

/// Идентификатор задания планировщика (сборка/исполнение).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct JobId(i64);

impl JobId {
    pub fn new(value: i64) -> Self {
        Self(value)
    }

    pub fn value(self) -> i64 {
        self.0
    }
}

/// Идентификатор узла слоя исполнения.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(i64);

impl NodeId {
    pub fn new(value: i64) -> Self {
        Self(value)
    }

    pub fn value(self) -> i64 {
        self.0
    }
}

/// Хеш сборочного контекста — ключ переиспользования образа (раздел 3.2.3).
/// Hex-представление криптографического хеша канонизированного контекста.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContextHash(String);

impl ContextHash {
    pub fn new(hex: impl Into<String>) -> Self {
        Self(hex.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Контентный адрес — hex-представление криптографического хеша содержимого.
/// Единица идентификации объектов (blob'ов) в контентно-адресуемом хранилище.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContentHash(String);

impl ContentHash {
    pub fn new(hex: impl Into<String>) -> Self {
        Self(hex.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Имя с пространством имён (например, `strategies/trend_follower/train`),
/// дающее древовидную организацию объектов (проектов, задач, артефактов).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct QualifiedName(String);

impl QualifiedName {
    pub fn new(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Сегменты имени по разделителю `/` (пустые сегменты отбрасываются).
    pub fn segments(&self) -> impl Iterator<Item = &str> {
        self.0.split('/').filter(|s| !s.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_namespaced_name_into_segments() {
        let name = QualifiedName::new("strategies/trend_follower/train");
        let segments: Vec<_> = name.segments().collect();
        assert_eq!(segments, ["strategies", "trend_follower", "train"]);
    }
}
