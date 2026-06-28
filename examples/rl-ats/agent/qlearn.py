"""Tabular Q-learning agent (dependency-free, seeded RNG, serializable)."""

from __future__ import annotations

import random

ACTIONS = [0, 1, 2]  # 0=flat, 1=long, 2=short
N_ACTIONS = len(ACTIONS)


class QAgent:
    def __init__(
        self,
        n_states: int = 15,
        n_actions: int = N_ACTIONS,
        lr: float = 0.1,
        gamma: float = 0.99,
        seed: int = 42,
    ) -> None:
        self.n_states = n_states
        self.n_actions = n_actions
        self.lr = lr
        self.gamma = gamma
        self.q: dict[int, list[float]] = {}
        self._rng = random.Random(seed)

    def _get_q(self, state: int) -> list[float]:
        if state not in self.q:
            self.q[state] = [0.0] * self.n_actions
        return self.q[state]

    def act_greedy(self, state: int) -> int:
        q = self._get_q(state)
        max_q = max(q)
        best = [i for i, v in enumerate(q) if v == max_q]
        return self._rng.choice(best)

    def act_epsilon_greedy(self, state: int, epsilon: float) -> int:
        if self._rng.random() < epsilon:
            return self._rng.randrange(self.n_actions)
        return self.act_greedy(state)

    def update(self, state: int, action: int, reward: float, next_state: int) -> None:
        q = self._get_q(state)
        next_max = max(self._get_q(next_state))
        q[action] += self.lr * (reward + self.gamma * next_max - q[action])

    def to_dict(self) -> dict:
        return {
            "n_states": self.n_states,
            "n_actions": self.n_actions,
            "lr": self.lr,
            "gamma": self.gamma,
            "q": {str(k): v for k, v in self.q.items()},
        }

    @classmethod
    def from_dict(cls, d: dict) -> "QAgent":
        agent = cls(
            n_states=d.get("n_states", 15),
            n_actions=d.get("n_actions", N_ACTIONS),
            lr=d.get("lr", 0.1),
            gamma=d.get("gamma", 0.99),
        )
        agent.q = {int(k): v for k, v in d.get("q", {}).items()}
        return agent
