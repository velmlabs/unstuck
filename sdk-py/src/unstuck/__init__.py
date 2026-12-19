"""Unstuck: human takeover for AI browser agents."""

from ._client import RemoteBrowser, Unstuck
from ._errors import PageClosedError, UnstuckConfigError, UnstuckDesktopError, UnstuckEngineError, UnstuckRescueError
from ._types import (
    AskAnswer,
    AskResult,
    AskStatus,
    DesktopHumanCheckEvent,
    DesktopRef,
    HumanCheck,
    RescueEvent,
    SiteSession,
    StoredCookie,
    TakeoverLink,
    TakeoverResult,
    TakeoverStatus,
)
from ._version import __version__
from ._wrap import PageGuard

__all__ = [
    "AskAnswer",
    "AskResult",
    "AskStatus",
    "DesktopHumanCheckEvent",
    "DesktopRef",
    "HumanCheck",
    "PageClosedError",
    "PageGuard",
    "RemoteBrowser",
    "RescueEvent",
    "SiteSession",
    "StoredCookie",
    "TakeoverLink",
    "TakeoverResult",
    "TakeoverStatus",
    "Unstuck",
    "UnstuckConfigError",
    "UnstuckDesktopError",
    "UnstuckEngineError",
    "UnstuckRescueError",
    "__version__",
]
