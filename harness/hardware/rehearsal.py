"""Synthetic routing outcomes only. No device APIs, state inspection or process access."""

from dataclasses import replace
from .policy import Clearance, Vacancy, Observation, Route, Slot, Refused
from ..evidence import Evidence


class Fake:
    def __init__(self, fault):
        self.fault = fault
        self.events = []
        self.clock = 0
        self.run = 0
        self.count = 0

    def event(self, name, cost=1):
        if self.fault == "slow_" + name and (
            name != "release"
            or self.run == 2
            and sum(n == "release" for _, n in self.events) == 2
        ):
            cost = 300
        self.clock += cost
        self.events.append([self.clock, name])
        return self.fault != name

    def elapsed(self):
        return self.clock

    def clearance(self):
        self.event("clearance")
        value = Clearance(*([True] * 13), margin_seconds=1)
        if self.fault in vars(value):
            return replace(value, **{self.fault: False})
        return value

    def vacancy(self, side):
        self.event(side)
        key = side if self.fault != "copy_up" or not self.run else "changed"
        value = Vacancy(*([True] * 9), lock_identity=key)
        if side == "guest" and (
            self.fault == "guest_conflict"
            or self.fault == "late_conflict"
            and self.events[-2][1] == "release"
            and self.run == 2
            and sum(n == "release" for _, n in self.events) == 3
        ):
            return replace(value, no_claimant=False, lock_test_released=False)
        if self.fault in vars(value):
            return replace(value, **{self.fault: False})
        return value

    def identify(self):
        self.event("identify", 120 if self.fault == "setup_timeout" else 1)
        return ("fake", "second") if self.fault == "ambiguous" else ("fake",)

    def attach(self, token):
        self.event("attach")
        value = Route(token, True, 1, True, True, True, True)
        if self.fault == "no_claimant_route":
            return replace(value, no_claimant=False)
        return (
            replace(value, **{self.fault: False})
            if self.fault in vars(value)
            else value
        )

    def prepare(self, route):
        return self.event("prepare")

    def launch(self, run):
        self.run = run
        self.count = 0
        self.first = self.clock + 1
        return self.event("launch")

    def observe(self):
        self.event("observe", 11 if self.fault == "timeout" else 1)
        self.count += 1
        n = self.count
        value = Observation(
            str(self.run),
            n * 7,
            n,
            self.clock,
            self.first,
            "Device",
            "Host",
            2,
            1_000_000,
            16384,
            True,
            True,
            True,
            True,
        )
        if self.fault == "stalled":
            return replace(value, received=1)
        if self.fault == "same_session":
            return replace(value, session="1")
        if self.fault in vars(value):
            return replace(value, **{self.fault: False})
        return value

    def safe_prompt(self):
        return self.event("prompt", 0)

    def close_confirmed(self):
        return self.event("close", 16 if self.fault == "close_timeout" else 1)

    def released(self):
        return self.event("release")

    def retire(self):
        return self.event("retire")

    def detach(self, token):
        assert token == "fake"
        return self.event("detach")

    def returned(self, token):
        return self.event("return", 300 if self.fault == "expiry" else 1)

    def disposition(self, available):
        self.event("available" if available else "unavailable", 0)


def dry_run():
    evidence = Evidence("synthetic routing")
    inputs = (
        "operator reviewed_sheet coordinator exclusive_slot assigned_role setup_confirmed "
        "production_package executable_matches image_matches controller_matches sandbox_rehearsal "
        "competitors_excluded routing_supported margin_seconds real_account trusted_paths "
        "owner_and_modes single_link stable_inode lock_test_released no_endpoint no_claimant "
        "embargo ambiguous setup_timeout"
    ).split()
    uncertain = (
        "correlation logic matching_count exclusively_transferred unique_character_node "
        "existing_access no_claimant_route launch prompt close release retire timeout "
        "close_timeout copy_up guest_conflict late_conflict slow_attach slow_release slow_retire"
    ).split()
    invalid = (
        "source role channels rate samples readable_traces qualifications_visible "
        "valid_reference_readout no_warning stalled same_session"
    ).split()
    cases = [
        "success",
        *inputs,
        *uncertain,
        *invalid,
        "slow_detach",
        "prepare",
        "detach",
        "return",
        "expiry",
    ]
    for case in cases:
        adapter = Fake(case)
        try:
            Slot(adapter).execute()
        except Refused as exc:
            assert case != "success"
            outcome = str(exc)
        else:
            assert case == "success", case
            outcome = "synthetic only"
        log = [event for _, event in adapter.events]
        assert log.count("attach") <= 1 and log.count("detach") <= 1
        assert log.count("launch") <= 2 and log.count("close") <= 2
        if case in inputs:
            assert "attach" not in log
        if case in uncertain:
            assert "detach" not in log and log[-1] == "unavailable", case
        if case in ("guest_conflict", "late_conflict", "slow_release"):
            assert "retire" not in log and log[-2] in ("guest", "release")
        if case.startswith("slow_"):
            assert log[-2:] == [case[5:], "unavailable"] and adapter.clock >= 300
        if case in invalid and case != "same_session":
            assert (
                log.count("launch") == 1
                and log.count("close") == 1
                and log[-1] == "available"
            )
        if case in ("detach", "return", "expiry"):
            assert log[-1] == "unavailable"
        if case == "success":
            assert log.count("observe") == 6 and log.count("close") == 2
            assert log[-4:] == ["detach", "return", "host", "available"]
        evidence.report(case, dict(outcome=outcome, events=adapter.events))
    evidence.finish("no real operations")
    print(
        len(cases), "synthetic routing cases; zero hardware operations", evidence.path
    )
