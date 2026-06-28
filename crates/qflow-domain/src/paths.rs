//! Разрешение путей сборки относительно каталога `qflow.yaml`.
//!
//! Пути в манифесте (`build.containerfile`, `build.context`) автор задаёт
//! относительно каталога самого `qflow.yaml`, а не корня репозитория. Когда
//! задача лежит в подкаталоге (монорепо: `generator/qflow.yaml`), их нужно
//! «перебазировать» на корень репозитория. Логика чистая (без IO) — домен.

/// Каталог, содержащий файл (часть пути до последнего `/`); `""` если в корне.
pub fn parent_dir(path: &str) -> &str {
    match path.rfind('/') {
        Some(i) => &path[..i],
        None => "",
    }
}

/// Объединяет базовый каталог с относительным путём, нормализуя сегменты
/// `.`/`..` и отбрасывая пустые. Результат — путь от корня репозитория.
pub fn join_normalized(base: &str, rel: &str) -> String {
    let mut segments: Vec<&str> = Vec::new();
    for part in base.split('/').chain(rel.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            p => segments.push(p),
        }
    }
    segments.join("/")
}

/// Префикс каталога сборочного контекста для фильтрации дерева: нормализованный
/// каталог с завершающим `/`, либо `""` для корня репозитория.
pub fn context_prefix(base: &str, context: &str) -> String {
    let dir = join_normalized(base, context);
    if dir.is_empty() {
        String::new()
    } else {
        format!("{dir}/")
    }
}

/// Оставляет файлы дерева под префиксом каталога контекста и срезает префикс,
/// чтобы пути были относительны корню контекста (плоский `COPY` в Containerfile).
/// Пустой префикс — контекст в корне репозитория, дерево возвращается как есть.
pub fn scope_tree(prefix: &str, files: Vec<(String, Vec<u8>)>) -> Vec<(String, Vec<u8>)> {
    if prefix.is_empty() {
        return files;
    }
    files
        .into_iter()
        .filter_map(|(p, c)| p.strip_prefix(prefix).map(|s| (s.to_string(), c)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_dir_of_root_config_is_empty() {
        assert_eq!(parent_dir("qflow.yaml"), "");
    }

    #[test]
    fn parent_dir_of_nested_config() {
        assert_eq!(parent_dir("generator/qflow.yaml"), "generator");
        assert_eq!(parent_dir("a/b/c.yaml"), "a/b");
    }

    #[test]
    fn join_rebases_relative_path_onto_subdir() {
        assert_eq!(
            join_normalized("generator", "./Containerfile"),
            "generator/Containerfile"
        );
    }

    #[test]
    fn join_from_root_drops_leading_dot() {
        assert_eq!(join_normalized("", "./Containerfile"), "Containerfile");
    }

    #[test]
    fn join_context_dot_yields_base() {
        assert_eq!(join_normalized("generator", "."), "generator");
    }

    #[test]
    fn join_resolves_parent_segment() {
        assert_eq!(
            join_normalized("generator", "../shared/file"),
            "shared/file"
        );
    }

    #[test]
    fn context_prefix_for_subdir_has_trailing_slash() {
        assert_eq!(context_prefix("generator", "."), "generator/");
    }

    #[test]
    fn context_prefix_for_root_is_empty() {
        assert_eq!(context_prefix("", "."), "");
    }

    #[test]
    fn scope_tree_filters_and_strips_prefix() {
        let files = vec![
            ("generator/Cargo.toml".to_string(), b"a".to_vec()),
            ("generator/src/main.rs".to_string(), b"b".to_vec()),
            ("strategy/strategy.py".to_string(), b"c".to_vec()),
        ];
        let scoped = scope_tree("generator/", files);
        assert_eq!(
            scoped,
            vec![
                ("Cargo.toml".to_string(), b"a".to_vec()),
                ("src/main.rs".to_string(), b"b".to_vec()),
            ]
        );
    }

    #[test]
    fn scope_tree_empty_prefix_returns_all() {
        let files = vec![("Cargo.toml".to_string(), b"a".to_vec())];
        assert_eq!(scope_tree("", files.clone()), files);
    }
}
