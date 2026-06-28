//! Профиль сборки/запуска задачи.

/// Пара монтирования: путь в репозитории → путь в контейнере.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub source: String,
    pub target: String,
}

/// Профиль сборки/запуска задачи.
///
/// Тип профиля выводится из наличия монтирований:
/// непустой список `mounts` — профиль с монтированием (разработка),
/// пустой — воспроизводимый профиль (код входит в образ).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub containerfile: String,
    pub mounts: Vec<Mount>,
}

impl Profile {
    /// Воспроизводимый ли профиль (без монтирований).
    pub fn is_reproducible(&self) -> bool {
        self.mounts.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_without_mounts_is_reproducible() {
        let p = Profile {
            name: "release".into(),
            containerfile: "./Containerfile".into(),
            mounts: vec![],
        };
        assert!(p.is_reproducible());
    }

    #[test]
    fn profile_with_mounts_is_development() {
        let p = Profile {
            name: "dev".into(),
            containerfile: "./Containerfile".into(),
            mounts: vec![Mount {
                source: ".".into(),
                target: "/app".into(),
            }],
        };
        assert!(!p.is_reproducible());
    }
}
