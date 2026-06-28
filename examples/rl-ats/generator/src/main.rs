//! Задача-генератор OHLCV: публикует синтетические свечи в межзадачную шину
//! платформы (топик `ohlcv/{symbol}`). Окно задачи рисует их в реальном времени,
//! а стратегия (отдельная задача) подписывается на тот же топик.
//!
//! Контекст и шина — через `qflow_client::sdk` (см. `vendor/qflow-client`,
//! `scripts/vendor-sdk.sh`): `Context::from_env` читает `QFLOW_API`/`QFLOW_RUN_TOKEN`
//! и `GET /sdk/context`, `Context::bus()` подключается к WS `/bus`.

mod candles;

use candles::CandleGen;
use qflow_client::sdk::Context;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = Context::from_env().await?;

    let symbol = ctx.param_str("symbol", "demo");
    let interval_ms = ctx.param_i64("interval_ms", 1000).max(1) as u64;
    let count = ctx.param_i64("count", 300).max(0);
    let seed = ctx.param_i64("seed", 42) as u64;
    let volatility = ctx.param_f64("volatility", 0.02);

    let topic = format!("ohlcv/{symbol}");
    println!(
        "ohlcv generator: run={} symbol={symbol} count={count} interval_ms={interval_ms}",
        ctx.run_id
    );

    let mut bus = ctx.bus().await?;

    // Генерация: время свечей — модельное (шаг = interval), темп — реальный.
    let interval_secs = (interval_ms / 1000).max(1) as i64;
    let mut feed = CandleGen::new(seed, 100.0, volatility, now_secs(), interval_secs);

    let mut i = 0i64;
    while count == 0 || i < count {
        let candle = feed.next();
        let json_line = serde_json::to_string(&candle)?;
        bus.publish(&topic, serde_json::to_value(&candle)?).await?;
        ctx.append_output("candles.ndjson", &json_line)?;
        println!(
            "candle t={} o={:.2} h={:.2} l={:.2} c={:.2} v={:.0}",
            candle.t, candle.o, candle.h, candle.l, candle.c, candle.v
        );
        i += 1;
        tokio::time::sleep(Duration::from_millis(interval_ms)).await;
    }

    println!("ohlcv generator finished: {i} candles");
    Ok(())
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
