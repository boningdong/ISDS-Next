"""Reviewable contract for a future authorized host adapter. No hardware implementation."""

from dataclasses import dataclass
from typing import Protocol


@dataclass(frozen=True)
class Clearance:
    operator: bool
    reviewed_sheet: bool
    coordinator: bool
    exclusive_slot: bool
    assigned_role: bool
    setup_confirmed: bool
    production_package: bool
    executable_matches: bool
    image_matches: bool
    controller_matches: bool
    sandbox_rehearsal: bool
    competitors_excluded: bool
    routing_supported: bool
    margin_seconds: float


@dataclass(frozen=True)
class Vacancy:
    real_account: bool
    trusted_paths: bool
    owner_and_modes: bool
    single_link: bool
    stable_inode: bool
    lock_test_released: bool
    no_endpoint: bool
    no_claimant: bool
    embargo: bool
    lock_identity: str


@dataclass(frozen=True)
class Route:
    correlation: str
    logic: bool
    matching_count: int
    exclusively_transferred: bool
    unique_character_node: bool
    existing_access: bool
    no_claimant: bool


@dataclass(frozen=True)
class Observation:
    session: str
    capture: int
    received: int
    elapsed: float
    first_frame: float
    source: str
    role: str
    channels: int
    rate: int
    samples: int
    readable_traces: bool
    qualifications_visible: bool
    valid_reference_readout: bool
    no_warning: bool


class Adapter(Protocol):
    def elapsed(self) -> float: ...
    def clearance(self) -> Clearance: ...
    def vacancy(self, side: str) -> Vacancy: ...
    def identify(self) -> tuple[str, ...]: ...
    def attach(self, token: str) -> Route: ...
    def prepare(self, route: Route) -> bool: ...
    def launch(self, run: int) -> bool: ...
    def observe(self) -> Observation: ...
    def safe_prompt(self) -> bool: ...
    def close_confirmed(self) -> bool: ...
    def released(self) -> bool: ...
    def retire(self) -> bool: ...
    def detach(self, token: str) -> bool: ...
    def returned(self, token: str) -> bool: ...
    def disposition(self, available: bool) -> None: ...


class Refused(RuntimeError):
    pass


def require(ok, reason):
    if not ok:
        raise Refused(reason)


class Slot:
    def __init__(self, adapter: Adapter):
        self.host = adapter
        self.locks = {}
        self.phase = "vacant"
        self.last_time = 0
        self.token = None
        self.margin = 1
        self.close_deadline = 0
        self.setup = None

    def now(self):
        value = self.host.elapsed()
        require(self.last_time <= value < 300, "slot expired or invalid clock")
        self.last_time = value
        return value

    def checked(self, operation, *args, deadline=300):
        require(self.now() + self.margin < deadline, "insufficient time")
        result = operation(*args)
        require(self.now() < deadline, "operation exceeded deadline")
        return result

    def vacancy(self, side, deadline=300):
        prior = self.phase
        self.phase = "ownership unverified"
        check = self.checked(self.host.vacancy, side, deadline=deadline)
        require(
            all(v is True for k, v in vars(check).items() if k != "lock_identity")
            and check.lock_identity
            and self.locks.setdefault(side, check.lock_identity) == check.lock_identity,
            "uncertain " + side + " ownership",
        )
        self.phase = prior

    def transfer(self):
        self.setup = self.checked(self.host.clearance, deadline=120)
        self.margin = self.setup.margin_seconds
        require(
            0 < self.margin < 15
            and all(
                v is True for k, v in vars(self.setup).items() if k != "margin_seconds"
            ),
            "missing clearance",
        )
        self.vacancy("host", 120)
        identities = self.checked(self.host.identify, deadline=120)
        require(len(identities) == 1 and identities[0], "ambiguous instrument")
        self.token = identities[0]
        require(self.now() + self.margin < 120, "setup deadline")
        self.phase = "uncertain transfer"
        route = self.checked(self.host.attach, self.token, deadline=120)
        require(
            route.correlation == self.token
            and route.logic
            and route.matching_count == 1
            and route.exclusively_transferred
            and route.unique_character_node
            and route.existing_access
            and route.no_claimant,
            "uncertain routing",
        )
        require(
            self.checked(self.host.prepare, route, deadline=120), "runtime unavailable"
        )
        self.phase = "attached"

    def close(self):
        # Never repeat an outstanding close or infer release from a missing window.
        self.phase = "close pending"
        require(
            self.checked(self.host.safe_prompt, deadline=self.close_deadline),
            "unsafe close",
        )
        request = self.now()
        require(
            request <= self.close_deadline
            and self.checked(self.host.close_confirmed, deadline=request + 15),
            "close failed",
        )
        require(
            self.checked(self.host.released, deadline=request + 15) is True,
            "release uncertain",
        )
        self.vacancy("guest", request + 15)
        require(self.now() <= request + 15, "close timed out")
        self.phase = "attached"

    def run(self, index, previous, deadline):
        self.vacancy("host", deadline)
        self.vacancy("guest", deadline)
        require(
            self.checked(self.host.clearance, deadline=deadline) == self.setup,
            "changed clearance",
        )
        start = self.now()
        require(
            start + self.margin < deadline and start + 45 + self.margin < 240,
            "no margin",
        )
        self.close_deadline = start + 30
        self.phase = "uncertain launch"
        require(
            self.checked(self.host.launch, index, deadline=self.close_deadline),
            "launch failed",
        )
        self.phase = "active"
        last = None
        for _ in range(3):
            item = self.checked(self.host.observe, deadline=self.close_deadline)
            self.close_deadline = min(self.close_deadline, item.first_frame + 10)
            require(
                start <= item.first_frame <= item.elapsed <= self.now()
                and self.now() + self.margin < self.close_deadline,
                "observation timed out",
            )
            require(
                item.session
                and item.session != previous
                and item.source == "Device"
                and item.role == "Host"
                and item.channels == 2
                and item.rate == 1_000_000
                and item.samples == 16_384
                and item.capture > 0
                and item.received > 0
                and item.readable_traces
                and item.qualifications_visible
                and item.valid_reference_readout
                and item.no_warning,
                "invalid observation",
            )
            if last:
                require(
                    item.session == last.session
                    and item.first_frame == last.first_frame
                    and item.capture > last.capture
                    and item.received > last.received
                    and 0.5 <= item.elapsed - last.elapsed <= 2,
                    "stalled or inconsistent session",
                )
            last = item
        self.close()
        require(self.now() <= start + 45, "run exceeded deadline")
        return last.session

    def release(self):
        if self.phase == "active":
            self.close()
        if self.phase != "attached":
            return
        self.phase = "verifying release"
        require(self.checked(self.host.released) is True, "guest release uncertain")
        self.vacancy("guest")
        self.vacancy("host")
        require(self.checked(self.host.retire) is True, "remaining consumer")
        self.phase = "uncertain return"
        require(
            self.checked(self.host.detach, self.token) is True
            and self.checked(self.host.returned, self.token) is True,
            "return failed",
        )
        self.vacancy("host")
        self.now()
        self.phase = "vacant"

    def execute(self):
        try:
            self.transfer()
            first = self.run(1, None, 120)
            self.run(2, first, self.now() + 30)
        finally:
            try:
                self.release()
            finally:
                self.host.disposition(self.phase == "vacant")
