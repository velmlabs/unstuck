import asyncio
import json
import os
import pytest

from unstuck import (
    DesktopHumanCheckEvent,
    DesktopRef,
    Unstuck,
    UnstuckDesktopError,
    UnstuckEngineError,
)
from conftest import write_engine


_STDIO_PRELUDE = """
import json as _json, sys as _sys
if len(_sys.argv) > 1 and _sys.argv[1] == "--stdio":
    for _line in _sys.stdin:
        _m = _json.loads(_line)
        if _m.get("method") == "engine.hello":
            _sys.stdout.write(_json.dumps({"id": _m["id"], "result": {"engineVersion": "0.7.0", "protocolVersion": 1, "protocolMinor": 4, "capabilities": ["guard", "paintCheck", "ask", "detect", "desktop"]}}) + "\\n")
            _sys.stdout.flush()
        elif _m.get("method") == "shutdown":
            _sys.stdout.write(_json.dumps({"id": _m["id"], "result": {}}) + "\\n")
            _sys.stdout.flush()
            _sys.exit(0)
    _sys.exit(0)
"""


def _fake_desktop_engine(tmp_path, script: str) -> str:
    import textwrap
    return write_engine(tmp_path, _STDIO_PRELUDE + "\n" + textwrap.dedent(script))


async def test_remote_browser_connects_passes_flags_and_cleans_up(tmp_path):
    log = tmp_path / "args.json"
    exit_marker = tmp_path / "exited.txt"
    engine = _fake_desktop_engine(
        tmp_path,
        f"""
        import json, os, signal, sys, time
        with open({str(log)!r}, "w") as f:
            json.dump({{
                "argv": sys.argv[1:],
                "relay": os.environ.get("UNSTUCK_RELAY_URL"),
                "agent_key": os.environ.get("UNSTUCK_AGENT_KEY"),
                "agent_name": os.environ.get("UNSTUCK_AGENT_NAME"),
            }}, f)
        def on_term(_sig, _frame):
            with open({str(exit_marker)!r}, "w") as f:
                f.write("terminated")
            sys.exit(0)
        signal.signal(signal.SIGTERM, on_term)
        sys.stdout.write(json.dumps({{
            "wsEndpoint": "ws://127.0.0.1:9222/devtools/browser/abc123",
            "desktop": {{"id": "dsk_1", "name": "Work Mac"}},
        }}) + "\\n")
        sys.stdout.flush()
        while True:
            time.sleep(0.05)
        """,
    )

    client = Unstuck(
        engine_path=engine,
        relay="ws://127.0.0.1:8787",
        agent_key="ak_secret",
        agent_name="my-agent",
    )
    async with client.remote_browser(desktop="Work Mac", profile="work", port=9222) as rb:
        assert rb.ws_endpoint == "ws://127.0.0.1:9222/devtools/browser/abc123"
        assert rb.desktop == DesktopRef(id="dsk_1", name="Work Mac")

    recorded = json.loads(log.read_text())
    assert recorded["argv"] == [
        "desktop",
        "connect",
        "--json",
        "--desktop",
        "Work Mac",
        "--profile",
        "work",
        "--port",
        "9222",
    ]
    assert recorded["relay"] == "ws://127.0.0.1:8787"
    assert recorded["agent_key"] == "ak_secret"
    assert recorded["agent_name"] == "my-agent"
    assert exit_marker.read_text() == "terminated"


async def test_remote_browser_on_human_check_and_unsubscribe(tmp_path):
    engine = _fake_desktop_engine(
        tmp_path,
        """
        import json, signal, sys, time
        signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
        sys.stdout.write(json.dumps({
            "wsEndpoint": "ws://127.0.0.1:4444/devtools/browser/tok",
            "desktop": {"id": "dsk_2", "name": "Laptop"},
        }) + "\\n")
        sys.stdout.flush()
        time.sleep(0.05)
        sys.stderr.write("\\n")
        sys.stderr.write("[unstuck] person needed: challenge on shop.example https://viewer.unstuck.sh/s/1\\n")
        sys.stderr.write("[unstuck] person needed: 2fa on bank.example\\n")
        sys.stderr.write("unrelated stderr line\\n")
        sys.stderr.flush()
        time.sleep(0.1)
        sys.stderr.write("[unstuck] person needed: login on after-unsub.example https://viewer.unstuck.sh/s/2\\n")
        sys.stderr.flush()
        while True:
            time.sleep(0.05)
        """,
    )

    events: list[DesktopHumanCheckEvent] = []
    got_two = asyncio.Event()

    async with Unstuck(engine_path=engine).remote_browser() as rb:
        def on_check(ev: DesktopHumanCheckEvent) -> None:
            events.append(ev)
            if len(events) >= 2:
                got_two.set()

        unsub = rb.on_human_check(on_check)
        await asyncio.wait_for(got_two.wait(), timeout=2.0)
        unsub()
        unsub()  # idempotent
        await asyncio.sleep(0.2)

    assert events == [
        DesktopHumanCheckEvent(kind="challenge", site="shop.example", viewer_url="https://viewer.unstuck.sh/s/1"),
        DesktopHumanCheckEvent(kind="2fa", site="bank.example", viewer_url=None),
    ]


@pytest.mark.parametrize("code", ["desktop_offline", "desktop_busy", "desktop_required", "desktop_stopped", "chrome_missing"])
async def test_remote_browser_maps_desktop_error_codes(tmp_path, code):
    engine = _fake_desktop_engine(
        tmp_path,
        f"""
        import sys
        sys.stderr.write({code!r} + "\\n")
        sys.stderr.flush()
        sys.exit(3)
        """,
    )

    with pytest.raises(UnstuckDesktopError) as exc_info:
        async with Unstuck(engine_path=engine).remote_browser():
            pass

    assert exc_info.value.code == code


async def test_remote_browser_handles_empty_stderr_and_invalid_json(tmp_path):
    engine_empty = _fake_desktop_engine(
        tmp_path,
        """
        import sys
        sys.exit(3)
        """,
    )
    with pytest.raises(UnstuckDesktopError) as exc1:
        async with Unstuck(engine_path=engine_empty).remote_browser():
            pass
    assert exc1.value.code == "desktop_offline"

    engine_bad_json = _fake_desktop_engine(
        tmp_path,
        """
        import sys
        sys.stdout.write("not json\\n")
        sys.stdout.flush()
        """,
    )
    with pytest.raises(UnstuckDesktopError) as exc2:
        async with Unstuck(engine_path=engine_bad_json).remote_browser():
            pass
    assert exc2.value.code == "desktop_offline"

    engine_bad_schema = _fake_desktop_engine(
        tmp_path,
        """
        import json, sys
        sys.stdout.write(json.dumps({"wsEndpoint": 123, "desktop": None}) + "\\n")
        sys.stdout.flush()
        """,
    )
    with pytest.raises(UnstuckDesktopError) as exc3:
        async with Unstuck(engine_path=engine_bad_schema).remote_browser():
            pass
    assert exc3.value.code == "desktop_offline"


async def test_remote_browser_missing_engine_raises_engine_error(tmp_path):
    missing = str(tmp_path / "does-not-exist")
    with pytest.raises(UnstuckEngineError):
        async with Unstuck(engine_path=missing).remote_browser():
            pass


async def test_remote_browser_kills_stubborn_process_on_close(tmp_path, monkeypatch):
    import unstuck._client as client_mod

    monkeypatch.setattr(client_mod, "SHUTDOWN_GRACE_S", 0.1)
    engine = _fake_desktop_engine(
        tmp_path,
        """
        import json, signal, sys, time
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        sys.stdout.write(json.dumps({
            "wsEndpoint": "ws://127.0.0.1:4555/devtools/browser/tok",
            "desktop": {"id": "dsk_3", "name": "Stubborn"},
        }) + "\\n")
        sys.stdout.flush()
        while True:
            time.sleep(0.05)
        """,
    )

    async with Unstuck(engine_path=engine).remote_browser() as rb:
        assert rb.ws_endpoint == "ws://127.0.0.1:4555/devtools/browser/tok"
    # Calling close() again is idempotent
    await rb.close()


async def test_remote_browser_cleans_up_subprocess_when_aenter_cancelled(tmp_path):
    started = tmp_path / "started.txt"
    terminated = tmp_path / "terminated.txt"
    engine = _fake_desktop_engine(
        tmp_path,
        f"""
        import signal, sys, time
        def on_term(_sig, _frame):
            with open({str(terminated)!r}, "w") as f:
                f.write("terminated")
            sys.exit(0)
        signal.signal(signal.SIGTERM, on_term)
        with open({str(started)!r}, "w") as f:
            f.write("started")
        while True:
            time.sleep(0.05)
        """,
    )

    rb = Unstuck(engine_path=engine).remote_browser()
    enter_task = asyncio.create_task(rb.__aenter__())
    deadline = asyncio.get_running_loop().time() + 5.0
    while not started.exists():
        assert asyncio.get_running_loop().time() < deadline, "fake engine did not start in time"
        await asyncio.sleep(0.01)

    enter_task.cancel()
    with pytest.raises(asyncio.CancelledError):
        await enter_task

    assert started.read_text() == "started"
    assert terminated.read_text() == "terminated"
    assert rb._proc is None
    assert rb._stderr_task is None
