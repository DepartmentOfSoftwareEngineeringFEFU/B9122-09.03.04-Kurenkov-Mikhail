//! Сборочный контекст и ключ переиспользования образа (раздел 3.2.3).
//!
//! Ключ переиспользования — криптографический хеш набора байт, фактически
//! влияющих на содержимое образа: инструкции сборки (Containerfile), build-args
//! и — **только для воспроизводимого профиля** — дерево рабочего каталога
//! (код входит в контекст). Для профиля с монтированием код исключён из
//! контекста, поэтому дерево на ключ не влияет и образ окружения
//! переиспользуется между правками кода.
//!
//! Домен НЕ хеширует криптографически (это IO/деталь): здесь — лишь детерминированная
//! канонизация контекста в байты. Хеширование делает прикладной слой через порт
//! `Hasher`, получая [`crate::ids::ContextHash`].

use crate::task::ResolvedProfile;
use std::collections::BTreeMap;

/// Сборочный контекст профиля в канонизируемой форме.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildContext {
    /// Содержимое Containerfile (инструкции сборки).
    pub containerfile: String,
    /// Build-args (после слияния global→profile).
    pub args: BTreeMap<String, String>,
    /// Дерево рабочего каталога (путь → содержимое) — включается в контекст
    /// только для воспроизводимого профиля.
    pub tree: Option<Vec<(String, Vec<u8>)>>,
}

impl BuildContext {
    /// Строит контекст из эффективного профиля: дерево включается лишь если
    /// профиль воспроизводимый (без монтирований).
    pub fn for_profile(
        resolved: &ResolvedProfile,
        containerfile: String,
        tree: Vec<(String, Vec<u8>)>,
    ) -> Self {
        Self {
            containerfile,
            args: resolved.args.clone(),
            tree: if resolved.is_reproducible() {
                Some(tree)
            } else {
                None
            },
        }
    }

    /// Детерминированная сериализация контекста в байты (вход для хеширования).
    /// Поля разделены управляющими байтами, args отсортированы (`BTreeMap`),
    /// файлы дерева — по пути; содержимое предваряется длиной (однозначность
    /// при произвольных байтах). Дерево присутствует только если задано.
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"containerfile\x00");
        out.extend_from_slice(self.containerfile.as_bytes());
        out.push(0x1e);
        out.extend_from_slice(b"args\x00");
        for (k, v) in &self.args {
            out.extend_from_slice(k.as_bytes());
            out.push(0x1f);
            out.extend_from_slice(v.as_bytes());
            out.push(0x1f);
        }
        out.push(0x1e);
        if let Some(tree) = &self.tree {
            out.extend_from_slice(b"tree\x00");
            let mut files: Vec<&(String, Vec<u8>)> = tree.iter().collect();
            files.sort_by(|a, b| a.0.cmp(&b.0));
            for (path, content) in files {
                out.extend_from_slice(path.as_bytes());
                out.push(0x1f);
                out.extend_from_slice(&(content.len() as u64).to_le_bytes());
                out.extend_from_slice(content);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Mount;
    use crate::task::ResolvedProfile;

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn reproducible(args: &[(&str, &str)]) -> ResolvedProfile {
        ResolvedProfile {
            name: "release".into(),
            containerfile: Some("./Containerfile".into()),
            context: Some(".".into()),
            args: map(args),
            command: None,
            workdir: None,
            env: BTreeMap::new(),
            labels: None,
            mounts: vec![],
        }
    }

    fn development(args: &[(&str, &str)]) -> ResolvedProfile {
        ResolvedProfile {
            mounts: vec![Mount {
                source: ".".into(),
                target: "/app".into(),
            }],
            ..reproducible(args)
        }
    }

    fn tree(files: &[(&str, &[u8])]) -> Vec<(String, Vec<u8>)> {
        files
            .iter()
            .map(|(p, c)| (p.to_string(), c.to_vec()))
            .collect()
    }

    #[test]
    fn identical_context_yields_identical_bytes() {
        let t = tree(&[("train.py", b"print(1)")]);
        let a = BuildContext::for_profile(&reproducible(&[("A", "1")]), "FROM x".into(), t.clone());
        let b = BuildContext::for_profile(&reproducible(&[("A", "1")]), "FROM x".into(), t);
        assert_eq!(a.canonical_bytes(), b.canonical_bytes());
    }

    #[test]
    fn containerfile_change_changes_bytes() {
        let a = BuildContext::for_profile(&reproducible(&[]), "FROM x".into(), vec![]);
        let b = BuildContext::for_profile(&reproducible(&[]), "FROM y".into(), vec![]);
        assert_ne!(a.canonical_bytes(), b.canonical_bytes());
    }

    #[test]
    fn args_change_changes_bytes() {
        let a = BuildContext::for_profile(&reproducible(&[("A", "1")]), "FROM x".into(), vec![]);
        let b = BuildContext::for_profile(&reproducible(&[("A", "2")]), "FROM x".into(), vec![]);
        assert_ne!(a.canonical_bytes(), b.canonical_bytes());
    }

    #[test]
    fn tree_does_not_affect_development_profile() {
        let a = BuildContext::for_profile(
            &development(&[]),
            "FROM x".into(),
            tree(&[("train.py", b"print(1)")]),
        );
        let b = BuildContext::for_profile(
            &development(&[]),
            "FROM x".into(),
            tree(&[("train.py", b"print(2)")]),
        );
        assert_eq!(a.tree, None);
        assert_eq!(a.canonical_bytes(), b.canonical_bytes());
    }

    #[test]
    fn tree_file_change_affects_reproducible_profile() {
        let a = BuildContext::for_profile(
            &reproducible(&[]),
            "FROM x".into(),
            tree(&[("train.py", b"print(1)")]),
        );
        let b = BuildContext::for_profile(
            &reproducible(&[]),
            "FROM x".into(),
            tree(&[("train.py", b"print(2)")]),
        );
        assert!(a.tree.is_some());
        assert_ne!(a.canonical_bytes(), b.canonical_bytes());
    }

    #[test]
    fn tree_file_order_does_not_affect_bytes() {
        let a = BuildContext::for_profile(
            &reproducible(&[]),
            "FROM x".into(),
            tree(&[("a.py", b"1"), ("b.py", b"2")]),
        );
        let b = BuildContext::for_profile(
            &reproducible(&[]),
            "FROM x".into(),
            tree(&[("b.py", b"2"), ("a.py", b"1")]),
        );
        assert_eq!(a.canonical_bytes(), b.canonical_bytes());
    }

    #[test]
    fn tree_added_file_changes_bytes() {
        let a =
            BuildContext::for_profile(&reproducible(&[]), "FROM x".into(), tree(&[("a.py", b"1")]));
        let b = BuildContext::for_profile(
            &reproducible(&[]),
            "FROM x".into(),
            tree(&[("a.py", b"1"), ("b.py", b"2")]),
        );
        assert_ne!(a.canonical_bytes(), b.canonical_bytes());
    }
}
