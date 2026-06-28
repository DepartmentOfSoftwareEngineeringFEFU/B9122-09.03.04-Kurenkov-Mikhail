//! Манифест версии артефакта — отображение путей на контентные адреса —
//! и чистые предикаты над ним (равенство набора файлов, нумерация версий).

use crate::ids::ContentHash;

/// Запись манифеста: путь файла, хеш его содержимого и размер в байтах.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestEntry {
    pub path: String,
    pub hash: ContentHash,
    pub size: i64,
}

/// Манифест версии — список записей (путь → хеш). Неизменяем по построению.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Manifest {
    pub entries: Vec<ManifestEntry>,
}

impl Manifest {
    pub fn new(entries: Vec<ManifestEntry>) -> Self {
        Self { entries }
    }

    /// Нормализованный набор файлов: пары `(путь, хеш)`, отсортированные по пути.
    /// Размер не входит — он производный от содержимого (хеша).
    pub fn fileset(&self) -> Vec<(&str, &ContentHash)> {
        let mut set: Vec<(&str, &ContentHash)> = self
            .entries
            .iter()
            .map(|e| (e.path.as_str(), &e.hash))
            .collect();
        set.sort_by(|a, b| a.0.cmp(b.0));
        set
    }

    /// Совпадают ли наборы файлов (пути→хеши) безотносительно порядка записей.
    pub fn eq_fileset(&self, other: &Manifest) -> bool {
        self.fileset() == other.fileset()
    }

    /// Номер следующей версии: первая версия — `1`, иначе `последняя + 1`.
    pub fn next_version_number(last: Option<i64>) -> i64 {
        last.map(|n| n + 1).unwrap_or(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, hash: &str) -> ManifestEntry {
        ManifestEntry {
            path: path.to_string(),
            hash: ContentHash::new(hash),
            size: 1,
        }
    }

    #[test]
    fn equal_filesets_match() {
        let a = Manifest::new(vec![entry("a", "h1"), entry("b", "h2")]);
        let b = Manifest::new(vec![entry("a", "h1"), entry("b", "h2")]);
        assert!(a.eq_fileset(&b));
    }

    #[test]
    fn order_independent() {
        let a = Manifest::new(vec![entry("a", "h1"), entry("b", "h2")]);
        let b = Manifest::new(vec![entry("b", "h2"), entry("a", "h1")]);
        assert!(a.eq_fileset(&b));
    }

    #[test]
    fn different_hash_differs() {
        let a = Manifest::new(vec![entry("a", "h1")]);
        let b = Manifest::new(vec![entry("a", "h2")]);
        assert!(!a.eq_fileset(&b));
    }

    #[test]
    fn different_paths_differ() {
        let a = Manifest::new(vec![entry("a", "h1")]);
        let b = Manifest::new(vec![entry("a", "h1"), entry("b", "h1")]);
        assert!(!a.eq_fileset(&b));
    }

    #[test]
    fn first_version_is_one() {
        assert_eq!(Manifest::next_version_number(None), 1);
    }

    #[test]
    fn next_version_increments() {
        assert_eq!(Manifest::next_version_number(Some(3)), 4);
    }
}
