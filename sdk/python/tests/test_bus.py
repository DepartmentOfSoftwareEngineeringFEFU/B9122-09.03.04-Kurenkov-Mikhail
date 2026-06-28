"""Тесты SDK-клиента межзадачной шины (Python): Bus.subscribe/publish/recv."""

import json

from qflow.bus import Bus


class FakeWs:
    def __init__(self, incoming=None):
        self.sent = []
        self._incoming = list(incoming or [])

    def send(self, text):
        self.sent.append(json.loads(text))

    def recv(self):
        return self._incoming.pop(0)

    def close(self):
        self.closed = True


def test_subscribe_sends_subscribe_message():
    ws = FakeWs()
    bus = Bus(ws)
    bus.subscribe(["ohlcv/demo"])
    assert ws.sent == [{"type": "Subscribe", "topics": ["ohlcv/demo"]}]


def test_unsubscribe_sends_unsubscribe_message():
    ws = FakeWs()
    bus = Bus(ws)
    bus.unsubscribe(["ohlcv/demo"])
    assert ws.sent == [{"type": "Unsubscribe", "topics": ["ohlcv/demo"]}]


def test_publish_sends_publish_message_with_payload():
    ws = FakeWs()
    bus = Bus(ws)
    bus.publish("signals/demo", {"side": "buy"})
    assert ws.sent == [{"type": "Publish", "topic": "signals/demo", "payload": {"side": "buy"}}]


def test_recv_parses_json_message():
    raw = json.dumps(
        {"type": "Message", "topic": "ohlcv/demo", "payload": {"c": 1.0}, "run_id": 1, "ts": 0}
    )
    ws = FakeWs(incoming=[raw])
    bus = Bus(ws)
    msg = bus.recv()
    assert msg == {"type": "Message", "topic": "ohlcv/demo", "payload": {"c": 1.0}, "run_id": 1, "ts": 0}


def test_recv_returns_none_on_empty_frame():
    ws = FakeWs(incoming=[""])
    bus = Bus(ws)
    assert bus.recv() is None


def test_recv_returns_none_when_connection_closed():
    class ClosedWs(FakeWs):
        def recv(self):
            raise ConnectionError("closed")

    bus = Bus(ClosedWs())
    assert bus.recv() is None
