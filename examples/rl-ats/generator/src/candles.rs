//! Детерминированный генератор свечей OHLCV (случайное блуждание).
//!
//! Без внешних зависимостей и без сети — чистая логика, пригодная для модульных
//! тестов. Сетевую публикацию в шину делает `main.rs`.

use serde::Serialize;

/// Свеча: время (unix-секунды) и цены open/high/low/close + объём.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Candle {
    pub t: i64,
    pub o: f64,
    pub h: f64,
    pub l: f64,
    pub c: f64,
    pub v: f64,
}

/// Генератор свечей: случайное блуждание цены с заданной волатильностью.
/// Детерминирован при фиксированном `seed` (xorshift64) — удобно для тестов.
pub struct CandleGen {
    rng: u64,
    price: f64,
    volatility: f64,
    t: i64,
    interval_secs: i64,
}

impl CandleGen {
    pub fn new(seed: u64, start_price: f64, volatility: f64, start_ts: i64, interval_secs: i64) -> Self {
        Self {
            // Ненулевое начальное состояние: xorshift64 на нуле выдаёт только нули.
            rng: seed ^ 0x9E37_79B9_7F4A_7C15,
            price: start_price,
            volatility: volatility.max(0.0),
            t: start_ts,
            interval_secs: interval_secs.max(1),
        }
    }

    /// Следующее псевдослучайное число в [0, 1).
    fn unit(&mut self) -> f64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        // 53 значащих бита в [0,1).
        (x >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Симметричный шум в [-1, 1).
    fn noise(&mut self) -> f64 {
        self.unit() * 2.0 - 1.0
    }

    /// Очередная свеча. Цена закрытия становится открытием следующей.
    pub fn next(&mut self) -> Candle {
        let open = self.price;
        let close = (open * (1.0 + self.noise() * self.volatility)).max(0.01);
        // Тени выходят за пределы тела на долю волатильности.
        let wick_hi = self.unit() * self.volatility * 0.5;
        let wick_lo = self.unit() * self.volatility * 0.5;
        let high = open.max(close) * (1.0 + wick_hi);
        let low = (open.min(close) * (1.0 - wick_lo)).max(0.01);
        let volume = 1000.0 * (0.5 + self.unit());

        let candle = Candle {
            t: self.t,
            o: open,
            h: high,
            l: low,
            c: close,
            v: volume,
        };
        self.price = close;
        self.t += self.interval_secs;
        candle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_for_fixed_seed() {
        let mut a = CandleGen::new(42, 100.0, 0.02, 1_000, 60);
        let mut b = CandleGen::new(42, 100.0, 0.02, 1_000, 60);
        for _ in 0..50 {
            assert_eq!(a.next(), b.next());
        }
    }

    #[test]
    fn different_seeds_diverge() {
        let mut a = CandleGen::new(1, 100.0, 0.02, 0, 60);
        let mut b = CandleGen::new(2, 100.0, 0.02, 0, 60);
        assert_ne!(a.next().c, b.next().c);
    }

    #[test]
    fn ohlc_invariants_hold() {
        let mut g = CandleGen::new(7, 100.0, 0.05, 0, 60);
        for _ in 0..1000 {
            let k = g.next();
            assert!(k.l <= k.o && k.l <= k.c, "low ниже тела: {k:?}");
            assert!(k.h >= k.o && k.h >= k.c, "high выше тела: {k:?}");
            assert!(k.l <= k.h, "low <= high: {k:?}");
            assert!(k.v > 0.0, "объём положителен: {k:?}");
            assert!(k.o > 0.0 && k.c > 0.0, "цены положительны: {k:?}");
        }
    }

    #[test]
    fn time_advances_by_interval() {
        let mut g = CandleGen::new(3, 50.0, 0.01, 1_700_000_000, 300);
        assert_eq!(g.next().t, 1_700_000_000);
        assert_eq!(g.next().t, 1_700_000_300);
        assert_eq!(g.next().t, 1_700_000_600);
    }
}
