"""OHLCV bar window → discrete state for tabular Q-learning.

State = (ratio_bucket, return_bucket): 5 × 3 = 15 states.
"""

from __future__ import annotations

N_FAST = 5
N_SLOW = 20
N_RATIO_BUCKETS = 5
N_RETURN_BUCKETS = 3
N_STATES = N_RATIO_BUCKETS * N_RETURN_BUCKETS  # 15


def compute_features(
    closes: list[float],
    fast: int = N_FAST,
    slow: int = N_SLOW,
) -> tuple[int, int] | None:
    """Returns (ratio_bucket, return_bucket) or None if insufficient data."""
    if len(closes) < slow:
        return None

    fast_sma = sum(closes[-fast:]) / fast
    slow_sma = sum(closes[-slow:]) / slow
    ratio = fast_sma / slow_sma - 1.0

    if ratio < -0.02:
        ratio_bucket = 0
    elif ratio < -0.01:
        ratio_bucket = 1
    elif ratio < 0.01:
        ratio_bucket = 2
    elif ratio < 0.02:
        ratio_bucket = 3
    else:
        ratio_bucket = 4

    if len(closes) < 2 or closes[-2] == 0:
        return_bucket = 1
    else:
        ret = closes[-1] / closes[-2] - 1.0
        if ret < -0.005:
            return_bucket = 0
        elif ret > 0.005:
            return_bucket = 2
        else:
            return_bucket = 1

    return (ratio_bucket, return_bucket)


def state_from_features(features: tuple[int, int] | None) -> int:
    """Encode (ratio_bucket, return_bucket) → int state. Returns -1 if None."""
    if features is None:
        return -1
    rb, ret = features
    return rb * N_RETURN_BUCKETS + ret
