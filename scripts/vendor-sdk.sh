#!/usr/bin/env bash
# Копирует исходники qflow-sdk (crates/qflow-client + crates/qflow-api-types) в
# examples/rf-ats/generator/vendor/, чтобы пример-генератор (изолированный
# контекст сборки контейнера — только каталог examples/rf-ats/generator)
# мог зависеть от SDK через path-зависимость. Перегенерировать после изменений
# crates/qflow-client/src или crates/qflow-api-types/src и закоммитить vendor/.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEST="$ROOT/examples/rf-ats/generator/vendor"

rm -rf "$DEST"
mkdir -p "$DEST/qflow-api-types" "$DEST/qflow-client"

cp -r "$ROOT/crates/qflow-api-types/src" "$DEST/qflow-api-types/src"
cp -r "$ROOT/crates/qflow-client/src" "$DEST/qflow-client/src"

cat > "$DEST/qflow-api-types/Cargo.toml" <<'EOF'
# Сгенерировано scripts/vendor-sdk.sh из crates/qflow-api-types — не редактировать вручную.
[package]
name = "qflow-api-types"
version = "0.1.0"
edition = "2021"
license = "MIT"
description = "Общий serde-контракт HTTP API между qflow-server и qflow-client. Без логики."

[dependencies]
serde = { version = "1", features = ["derive"] }
serde_json = "1"
EOF

cat > "$DEST/qflow-client/Cargo.toml" <<'EOF'
# Сгенерировано scripts/vendor-sdk.sh из crates/qflow-client — не редактировать вручную.
[package]
name = "qflow-client"
version = "0.1.0"
edition = "2021"
license = "MIT"
description = "HTTP/WS-клиент сервера + reference SDK для кода задач (Rust)."

[dependencies]
qflow-api-types = { path = "../qflow-api-types" }
reqwest = { version = "0.12", default-features = false, features = ["json"] }
anyhow = "1"
tokio = { version = "1", features = ["rt", "time", "macros"] }
tokio-tungstenite = "0.24"
futures-util = "0.3"
serde_json = "1"
notify = "6"
sha2 = "0.10"
hex = "0.4"
EOF

echo "vendored qflow-client + qflow-api-types into $DEST"
