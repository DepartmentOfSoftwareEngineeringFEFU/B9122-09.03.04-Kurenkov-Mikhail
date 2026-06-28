//! Прикладной слой.
//!
//! Объявляет ПОРТЫ (трейты), которые реализует инфраструктура, и use-case'ы,
//! зависящие только от портов и доменного слоя. Зависимость — только `qflow-domain`.
//! Конкретные адаптеры (SQLite/Podman/JWT/...) здесь НЕ упоминаются.
//! См. skill `clean-arch` и subagent `arch-reviewer`.

pub mod artifacts;
pub mod auth;
pub mod bus;
pub mod config_parse;
pub mod error;
pub mod events;
pub mod images;
pub mod ports;
pub mod projects;
pub mod repos;
pub mod run_files;
pub mod runs;
pub mod scheduler;
pub mod sdk;
pub mod tasks;
