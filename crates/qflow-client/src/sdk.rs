//! Reference SDK код задач (Rust): контекст запуска из окружения,
//! типизированный доступ к параметрам, каталог вывода запуска, межзадачная шина.

use crate::Client;
use anyhow::Context as _;
use futures_util::{SinkExt, StreamExt};
use qflow_api_types::{BusClientMsg, BusServerMsg, ParamValueDto};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

/// Контекст запуска: клиент API + данные `GET /sdk/context` + каталог вывода.
pub struct Context {
    pub client: Client,
    pub run_id: i64,
    pub task_id: i64,
    pub project_id: i64,
    pub profile: String,
    pub parameters: BTreeMap<String, ParamValueDto>,
    pub run_dir: PathBuf,
}

impl Context {
    /// Собирает контекст из переменных окружения, выставляемых узлом при запуске
    /// (`QFLOW_API`, `QFLOW_RUN_TOKEN`, `QFLOW_RUN_DIR`), и `GET /sdk/context`.
    pub async fn from_env() -> anyhow::Result<Self> {
        let api = std::env::var("QFLOW_API").context("QFLOW_API не задан")?;
        let token = std::env::var("QFLOW_RUN_TOKEN").context("QFLOW_RUN_TOKEN не задан")?;
        let run_dir = std::env::var("QFLOW_RUN_DIR").unwrap_or_else(|_| ".".to_string());
        let client = Client::new(api).with_token(token);
        let ctx = client.sdk_context().await?;
        Ok(Self {
            client,
            run_id: ctx.run_id,
            task_id: ctx.task_id,
            project_id: ctx.project_id,
            profile: ctx.profile,
            parameters: ctx.parameters,
            run_dir: PathBuf::from(run_dir),
        })
    }

    /// Каталог вывода запуска (`$QFLOW_RUN_DIR`), куда задача пишет файлы — сервер
    /// раздаёт их `GET /runs/{id}/file/{path}`.
    pub fn run_dir(&self) -> &Path {
        &self.run_dir
    }

    /// Дописывает строку (с переводом строки) в файл каталога вывода запуска,
    /// создавая недостающие родительские каталоги.
    pub fn append_output(&self, name: &str, line: &str) -> anyhow::Result<()> {
        let path = self.run_dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).context("создание каталога вывода")?;
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .with_context(|| format!("открытие {}", path.display()))?;
        writeln!(file, "{line}").context("запись строки вывода")?;
        Ok(())
    }

    pub fn param_str(&self, key: &str, default: &str) -> String {
        param_str(&self.parameters, key, default)
    }

    pub fn param_i64(&self, key: &str, default: i64) -> i64 {
        param_i64(&self.parameters, key, default)
    }

    pub fn param_f64(&self, key: &str, default: f64) -> f64 {
        param_f64(&self.parameters, key, default)
    }

    pub fn param_bool(&self, key: &str, default: bool) -> bool {
        param_bool(&self.parameters, key, default)
    }

    /// Адрес WS межзадачной шины для текущего проекта.
    pub fn bus_url(&self) -> String {
        bus_url(
            &self.client.base_url,
            self.client.token.as_deref().unwrap_or(""),
            self.project_id,
        )
    }

    /// Подключается к межзадачной шине текущего проекта.
    pub async fn bus(&self) -> anyhow::Result<Bus> {
        Bus::connect(&self.bus_url()).await
    }
}

/// Подключение к межзадачной шине (`WS /bus`): подписка на топики, публикация и
/// приём сообщений.
pub struct Bus {
    ws: WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>,
}

impl Bus {
    pub async fn connect(url: &str) -> anyhow::Result<Self> {
        let (ws, _resp) = connect_async(url).await.context("подключение к шине")?;
        Ok(Self { ws })
    }

    /// Подписывается на топики.
    pub async fn subscribe(&mut self, topics: &[String]) -> anyhow::Result<()> {
        self.send(&BusClientMsg::Subscribe {
            topics: topics.to_vec(),
        })
        .await
    }

    /// Отписывается от топиков.
    pub async fn unsubscribe(&mut self, topics: &[String]) -> anyhow::Result<()> {
        self.send(&BusClientMsg::Unsubscribe {
            topics: topics.to_vec(),
        })
        .await
    }

    /// Публикует сообщение в топик.
    pub async fn publish(&mut self, topic: &str, payload: serde_json::Value) -> anyhow::Result<()> {
        self.send(&BusClientMsg::Publish {
            topic: topic.to_string(),
            payload,
        })
        .await
    }

    async fn send(&mut self, msg: &BusClientMsg) -> anyhow::Result<()> {
        let text = serde_json::to_string(msg).context("сериализация сообщения шины")?;
        self.ws
            .send(Message::Text(text))
            .await
            .context("отправка в шину")?;
        Ok(())
    }

    /// Следующее сообщение шины (пропускает не-текстовые кадры, `None` при закрытии).
    pub async fn recv(&mut self) -> anyhow::Result<Option<BusServerMsg>> {
        while let Some(msg) = self.ws.next().await {
            match msg.context("чтение из шины")? {
                Message::Text(text) => {
                    return Ok(Some(
                        serde_json::from_str(&text).context("разбор сообщения шины")?,
                    ))
                }
                Message::Close(_) => return Ok(None),
                _ => continue,
            }
        }
        Ok(None)
    }
}

/// Строковое представление параметра (или `default`, если параметр отсутствует).
pub fn param_str(params: &BTreeMap<String, ParamValueDto>, key: &str, default: &str) -> String {
    match params.get(key) {
        Some(ParamValueDto::String(s)) => s.clone(),
        Some(ParamValueDto::Int(i)) => i.to_string(),
        Some(ParamValueDto::Float(f)) => f.to_string(),
        Some(ParamValueDto::Bool(b)) => b.to_string(),
        None => default.to_string(),
    }
}

/// Целочисленное представление параметра (или `default`).
pub fn param_i64(params: &BTreeMap<String, ParamValueDto>, key: &str, default: i64) -> i64 {
    match params.get(key) {
        Some(ParamValueDto::Int(i)) => *i,
        Some(ParamValueDto::Float(f)) => *f as i64,
        Some(ParamValueDto::String(s)) => s.parse().unwrap_or(default),
        _ => default,
    }
}

/// Вещественное представление параметра (или `default`).
pub fn param_f64(params: &BTreeMap<String, ParamValueDto>, key: &str, default: f64) -> f64 {
    match params.get(key) {
        Some(ParamValueDto::Float(f)) => *f,
        Some(ParamValueDto::Int(i)) => *i as f64,
        Some(ParamValueDto::String(s)) => s.parse().unwrap_or(default),
        _ => default,
    }
}

/// Логическое представление параметра (или `default`).
pub fn param_bool(params: &BTreeMap<String, ParamValueDto>, key: &str, default: bool) -> bool {
    match params.get(key) {
        Some(ParamValueDto::Bool(b)) => *b,
        Some(ParamValueDto::String(s)) => s.parse().unwrap_or(default),
        _ => default,
    }
}

/// Адрес WS межзадачной шины из базового адреса HTTP API (схема http→ws, https→wss).
pub fn bus_url(api_base: &str, token: &str, project_id: i64) -> String {
    let ws_base = if let Some(rest) = api_base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = api_base.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        api_base.to_string()
    };
    format!("{ws_base}/bus?token={token}&project={project_id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> BTreeMap<String, ParamValueDto> {
        BTreeMap::from([
            (
                "symbol".to_string(),
                ParamValueDto::String("BTC".to_string()),
            ),
            ("fast".to_string(), ParamValueDto::Int(5)),
            ("volatility".to_string(), ParamValueDto::Float(0.02)),
            ("dry_run".to_string(), ParamValueDto::Bool(true)),
        ])
    }

    #[test]
    fn reads_typed_params_with_fallback_to_default() {
        let p = params();
        assert_eq!(param_str(&p, "symbol", "demo"), "BTC");
        assert_eq!(param_str(&p, "missing", "demo"), "demo");

        assert_eq!(param_i64(&p, "fast", 1), 5);
        assert_eq!(param_i64(&p, "missing", 1), 1);

        assert_eq!(param_f64(&p, "volatility", 0.0), 0.02);
        assert_eq!(param_f64(&p, "missing", 0.0), 0.0);

        assert!(param_bool(&p, "dry_run", false));
        assert!(!param_bool(&p, "missing", false));
    }

    #[test]
    fn coerces_across_types_via_string_parse() {
        let p = params();
        // int как строка/число доступен через все читатели по совместимым правилам.
        assert_eq!(param_i64(&p, "volatility", 0), 0); // Float -> i64 truncation
        assert_eq!(param_f64(&p, "fast", 0.0), 5.0); // Int -> f64
    }

    fn test_context(run_dir: PathBuf) -> Context {
        Context {
            client: Client::new("http://localhost:8080").with_token("tok"),
            run_id: 1,
            task_id: 1,
            project_id: 7,
            profile: "release".to_string(),
            parameters: params(),
            run_dir,
        }
    }

    #[test]
    fn append_output_creates_run_dir_and_appends_lines() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = test_context(dir.path().join("nested"));

        ctx.append_output("signals.ndjson", "{\"a\":1}").unwrap();
        ctx.append_output("signals.ndjson", "{\"a\":2}").unwrap();

        let content = std::fs::read_to_string(ctx.run_dir().join("signals.ndjson")).unwrap();
        assert_eq!(content, "{\"a\":1}\n{\"a\":2}\n");
    }

    #[test]
    fn context_bus_url_uses_client_base_token_and_project() {
        let ctx = test_context(PathBuf::from("."));
        assert_eq!(ctx.bus_url(), "ws://localhost:8080/bus?token=tok&project=7");
    }

    #[test]
    fn bus_url_rewrites_scheme_and_adds_query() {
        assert_eq!(
            bus_url("http://localhost:8080", "tok", 1),
            "ws://localhost:8080/bus?token=tok&project=1"
        );
        assert_eq!(
            bus_url("https://api.example", "tok", 2),
            "wss://api.example/bus?token=tok&project=2"
        );
    }
}
