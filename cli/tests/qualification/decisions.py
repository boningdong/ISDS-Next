"""Assertions on child observations, independent of the child's fault selection."""

from oracle import require


def ordered(events, *names):
    cursor = 0
    for name in names:
        cursor = events.index(name, cursor) + 1


def check_decisions(events, status, expected, clock, age):
    causes = [e["first_cause"] for e in events if isinstance(e, dict) and "first_cause" in e]
    require(len(causes) == int(status != 0), "missing or duplicate first cause")
    cause = causes[0] if causes else None
    if status != 0:
        require(cause and cause["code"] and cause["phase"], "empty denial")
    if expected:
        phase, codes = expected
        require(cause["phase"] == phase and cause["code"] in codes, "wrong first cause")
    if clock and age >= 250000000:
        require(
            cause["code"] == "expired"
            and cause["phase"] == clock
            and cause["age_ns"] == age
            and cause["deadline_ns"] > 0,
            "expiry observation",
        )
    if "reserved" in events:
        require(events.count("released") == 1, "lost release")
        ordered(events, "reserved", "released")
    if "startup" in events:
        if "startup server stop" in events:
            terminal = (
                "startup server cleanup"
                if "startup server cleanup" in events
                else "startup server stopped"
            )
            ordered(events, "startup server stop", terminal, "startup worker join")
        ordered(
            events,
            "reserved",
            "startup",
            "startup worker join",
            "startup worker joined",
            "startup retire",
            "retire attempt",
            "retired",
            "released",
        )
    if "unexpected discovery" in events:
        ordered(events, "reserved", "unexpected discovery", "released")
        require("retire attempt" not in events, "retired foreign endpoint")
    if "joined" in events:
        outcome = "retire error" if "retire error" in events else "retired"
        ordered(events, "stop", "joined", "retire attempt", outcome, "released")
        require(not ("retire error" in events and "retired" in events), "conflicting retirement")
    if "synced" in events:
        ordered(events, "retired", "released", "synced")
    return cause
