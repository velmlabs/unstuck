import os
import re
import time
from pathlib import Path

import pytest

import unstuck
from conftest import ENGINE, write_engine
from unstuck import UnstuckEngineError
from unstuck._engine import resolve_engine_path, spawn_engine


def test_lookup_prefers_explicit_then_env():
    assert resolve_engine_path("/a", {"UNSTUCK_ENGINE_PATH": "/b"}) == "/a"
    assert resolve_engine_path(None, {"UNSTUCK_ENGINE_PATH": "/b"}) == "/b"


def test_lookup_falls_back_to_bundled_binary(monkeypatch, tmp_path):
    bundled = tmp_path / "_bin" / "unstuck-engine"
    bundled.parent.mkdir()
    bundled.write_text("")
    monkeypatch.setattr("unstuck._engine._bundled_path", lambda: bundled)
    assert resolve_engine_path(None, {}) == str(bundled)


def test_lookup_error_names_everything_it_tried(monkeypatch, tmp_path):
    monkeypatch.setattr("unstuck._engine._bundled_path", lambda: tmp_path / "missing")
    with pytest.raises(UnstuckEngineError) as info:
        resolve_engine_path(None, {})
    msg = str(info.value)
    assert "engine_path" in msg and "UNSTUCK_ENGINE_PATH" in msg and str(tmp_path / "missing") in msg


def test_bundled_path_lives_inside_the_package():
    from unstuck._engine import _bundled_path

    assert _bundled_path().parent == Path(unstuck.__file__).parent / "_bin"


async def test_real_engine_handshake():
    e = await spawn_engine(str(ENGINE))
    assert re.match(r"^\d+\.\d+\.\d+", e.engine_version)
    e.kill()
    await e.wait()


async def test_host_and_port_are_passed_through(tmp_path):
    echo = write_engine(
        tmp_path,
        """
        import json, sys
        for line in sys.stdin:
            m = json.loads(line)
            sys.stdout.write(json.dumps({"id": m["id"], "result": {"engineVersion": " ".join(sys.argv[1:]), "protocolVersion": 1}}) + "\\n"); sys.stdout.flush()
        """,
    )
    e = await spawn_engine(echo, host="0.0.0.0", port=4321)
    assert e.engine_version == "--stdio --host 0.0.0.0 --port 4321"
    e.kill()
    await e.wait()


async def test_missing_binary_fails_fast_naming_the_path():
    t0 = time.monotonic()
    with pytest.raises(UnstuckEngineError) as info:
        await spawn_engine("/nonexistent/unstuck-engine")
    assert time.monotonic() - t0 < 2
    assert "/nonexistent/unstuck-engine" in str(info.value) and "UNSTUCK_ENGINE_PATH" in str(info.value)
    assert info.value.engine_path == "/nonexistent/unstuck-engine"


async def test_exit_before_hello(tmp_path):
    with pytest.raises(UnstuckEngineError) as info:
        await spawn_engine(write_engine(tmp_path, "import sys; sys.exit(3)"))
    assert "exited with code 3 before the handshake" in str(info.value)
    assert "UNSTUCK_ENGINE_PATH" in str(info.value)


async def test_silent_engine_times_out_and_is_killed(tmp_path):
    t0 = time.monotonic()
    with pytest.raises(UnstuckEngineError) as info:
        await spawn_engine(write_engine(tmp_path, "import time\nwhile True: time.sleep(1)"), handshake_timeout_s=0.3)
    assert "did not answer the handshake within 0.3 s" in str(info.value)
    assert "UNSTUCK_ENGINE_PATH" in str(info.value)
    assert time.monotonic() - t0 < 3


async def test_protocol_mismatch(tmp_path):
    bad = write_engine(
        tmp_path,
        """
        import json, sys
        for line in sys.stdin:
            m = json.loads(line)
            sys.stdout.write(json.dumps({"id": m["id"], "error": {"code": "protocol_mismatch", "message": "old engine"}}) + "\\n"); sys.stdout.flush()
        """,
    )
    with pytest.raises(UnstuckEngineError) as info:
        await spawn_engine(bad)
    assert "refused the handshake: old engine" in str(info.value) and "UNSTUCK_ENGINE_PATH" in str(info.value)


async def test_engine_exit_closes_the_rpc_channel(tmp_path):
    from unstuck._rpc import RpcCallError

    from conftest import scripted_engine

    e = await spawn_engine(scripted_engine(tmp_path, "sys.exit(7)"))
    with pytest.raises(RpcCallError) as info:
        await e.peer.request("takeover", {})
    assert info.value.code == "closed" and "exited with code 7" in str(info.value)
    assert await e.wait() == 7


async def test_relay_settings_reach_the_engine_environment(tmp_path):
    echo = write_engine(
        tmp_path,
        """
        import json, os, sys
        for line in sys.stdin:
            m = json.loads(line)
            v = "|".join([os.environ.get("UNSTUCK_RELAY_URL", ""), os.environ.get("UNSTUCK_AGENT_KEY", ""), "path" if os.environ.get("PATH") else "nopath"])
            sys.stdout.write(json.dumps({"id": m["id"], "result": {"engineVersion": v, "protocolVersion": 1}}) + "\\n"); sys.stdout.flush()
        """,
    )
    e = await spawn_engine(echo, relay="wss://relay.example", agent_key="KEY")
    assert e.engine_version == "wss://relay.example|KEY|path"
    e.kill()
    await e.wait()


async def test_an_inherited_device_key_does_not_reach_the_engine(tmp_path, monkeypatch):
    monkeypatch.setenv("UNSTUCK_DEVICE_KEY", "udk_example")
    monkeypatch.setenv("UNSTUCK_AGENT_KEY", "KEY")
    names = write_engine(
        tmp_path,
        """
        import json, os, sys
        for line in sys.stdin:
            m = json.loads(line)
            v = ",".join(k for k in sorted(os.environ) if k in ("UNSTUCK_AGENT_KEY", "UNSTUCK_DEVICE_KEY"))
            sys.stdout.write(json.dumps({"id": m["id"], "result": {"engineVersion": v, "protocolVersion": 1}}) + "\\n"); sys.stdout.flush()
        """,
    )
    e = await spawn_engine(names)
    assert e.engine_version == "UNSTUCK_AGENT_KEY"
    e.kill()
    await e.wait()


async def test_hello_sends_minor_4_and_reads_capabilities(tmp_path):
    from conftest import GuardEngine

    (tmp_path / "new").mkdir()
    new = GuardEngine(tmp_path / "new", [], capabilities=("guard", "paintCheck"))
    engine = await spawn_engine(new.path)
    assert engine.capabilities == frozenset({"guard", "paintCheck"}) and engine.engine_version == "fake-guard"
    assert new.calls("engine.hello")[0]["protocolMinor"] == 4
    engine.kill()
    await engine.wait()
    (tmp_path / "old").mkdir()
    old = GuardEngine(tmp_path / "old", [], capabilities=None)
    engine = await spawn_engine(old.path)
    assert engine.capabilities == frozenset()
    engine.kill()
    await engine.wait()


async def test_remote_browser_rejects_engine_without_desktop_capability(tmp_path):
    from conftest import GuardEngine
    from unstuck import Unstuck

    expected = "this engine can't connect to Unstuck Desktop (needs @velmlabs/unstuck-engine 0.7.0 or later)"
    for name, caps in (("none", None), ("v060", ("guard", "paintCheck", "ask", "detect"))):
        sub = tmp_path / name
        sub.mkdir()
        old = GuardEngine(sub, [], capabilities=caps)
        async with Unstuck(engine_path=old.path) as client:
            with pytest.raises(UnstuckEngineError, match=re.escape(expected)):
                async with client.remote_browser():
                    pass


async def test_remote_browser_reuses_running_engine_capabilities(tmp_path):
    from conftest import GuardEngine
    from unstuck import Unstuck

    expected = "this engine can't connect to Unstuck Desktop (needs @velmlabs/unstuck-engine 0.7.0 or later)"
    old_dir = tmp_path / "old"
    old_dir.mkdir()
    old = GuardEngine(old_dir, [], capabilities=("guard", "ask", "detect"))
    async with Unstuck(engine_path=old.path) as client:
        # Start the engine first so _client._engine is already running.
        await client._ensure_engine()
        with pytest.raises(UnstuckEngineError, match=re.escape(expected)):
            async with client.remote_browser():
                pass

    new_dir = tmp_path / "new"
    new_dir.mkdir()
    new_engine = write_engine(
        new_dir,
        """
        import json, signal, sys, time
        if len(sys.argv) > 1 and sys.argv[1] == "--stdio":
            for line in sys.stdin:
                m = json.loads(line)
                if m.get("method") == "engine.hello":
                    sys.stdout.write(json.dumps({"id": m["id"], "result": {"engineVersion": "0.7.0", "protocolVersion": 1, "protocolMinor": 4, "capabilities": ["desktop"]}}) + "\\n")
                    sys.stdout.flush()
                elif m.get("method") == "shutdown":
                    sys.stdout.write(json.dumps({"id": m["id"], "result": {}}) + "\\n")
                    sys.stdout.flush()
                    sys.exit(0)
            sys.exit(0)
        signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
        sys.stdout.write(json.dumps({"wsEndpoint": "ws://127.0.0.1:9999/devtools/browser/ok", "desktop": {"id": "dsk_ok", "name": "Mac"}}) + "\\n")
        sys.stdout.flush()
        while True:
            time.sleep(0.05)
        """,
    )
    async with Unstuck(engine_path=new_engine) as client:
        await client._ensure_engine()
        async with client.remote_browser() as rb:
            assert rb.ws_endpoint == "ws://127.0.0.1:9999/devtools/browser/ok"
