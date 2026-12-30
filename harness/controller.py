"""One serial application owner. Public UI references never encode selectors."""

import secrets
from .native.display import point


class Rejected(RuntimeError):
    pass


class Controller:
    def __init__(self, app):
        self.app = app
        self.document = None
        self.epoch = 0
        self.snapshot = None
        self.refs = {}
        self.active = False
        self.inputs = 0

    def observe(self, state=None):
        state = state or self.app.observe()
        ui = state["ui"]
        document = (
            state["process"],
            state["window"],
            ui["document"],
            ui["view"],
            state["session"]["generation"],
        )
        if document != self.document:
            if self.document is not None:
                self.app.clear()
            self.document = document
            self.epoch += 1
            self.snapshot = None
        return state

    def publish(self, state):
        self.snapshot = state
        self.refs = {secrets.token_hex(12): node for node in state["ui"]["nodes"]}
        self.token = secrets.token_hex(12)
        return {
            **state,
            "epoch": self.epoch,
            "snapshot": self.token,
            "ui": {
                **{k: v for k, v in state["ui"].items() if k != "pointerTrace"},
                "nodes": [dict(node, ref=key) for key, node in self.refs.items()],
            },
        }

    def target(self, state, args):
        old = self.snapshot
        if not old or self.token != args["snapshot"]:
            raise Rejected("STALE_SNAPSHOT")
        for key in ("focus", "width", "height", "scale"):
            if state["ui"][key] != old["ui"][key] or state["origin"] != old["origin"]:
                raise Rejected("LAYOUT_CHANGED")
        if "ref" not in args:
            if "key" in args:
                ui = state["ui"]
                focused = [n for n in ui["nodes"] if n.get("focused")]
                if not focused and ui.get("bodyFocus") and old["ui"].get("bodyFocus"):
                    return None
                if (
                    len(focused) != 1
                    or focused[0]["node"] != ui["focus"]
                    or focused[0] not in old["ui"]["nodes"]
                    or focused[0]["disabled"]
                    or not focused[0]["reachable"]
                ):
                    raise Rejected("STALE_FOCUS")
            return None
        node = self.refs.get(args["ref"])
        if not node or node not in state["ui"]["nodes"]:
            raise Rejected("STALE_TARGET")
        if node["disabled"] or not node["reachable"]:
            raise Rejected("UNAVAILABLE_TARGET")
        return node

    def call(self, name, args):
        if name == "revoke_dialog":
            self.app.clear()
            self.snapshot = None
            return {}
        if name == "start":
            if self.active:
                raise Rejected("ALREADY_STARTED")
            self.active = True
            self.document = None
            return self.publish(
                self.observe(self.app.launch(args.get("replay", False)))
            )
        if name == "stop":
            if not self.active:
                return {"alreadyExited": True}
            # A failed close can leave a native modal pending. Never issue it twice.
            self.active = False
            self.snapshot = None
            self.app.clear()
            return self.app.stop()
        if not self.active:
            raise Rejected("NOT_RUNNING")
        state = self.observe()
        if name == "snapshot":
            return self.publish(state)
        if name == "find":
            result = self.publish(state)
            result["ui"]["nodes"] = [
                n
                for n in result["ui"]["nodes"]
                if args["text"].casefold() in (n["name"] + " " + n["id"]).casefold()
            ]
            return result
        node = self.target(state, args)
        if name == "pointer":
            if args.get("action") == "resize_drag" and (
                node.get("role") != "canvas"
                or (state["ui"]["width"], state["ui"]["height"]) != (1440, 900)
            ):
                raise Rejected("INVALID_DRAG")
            px = point(
                node, args.get("x", 0.5), args.get("y", 0.5), state["ui"]["scale"]
            )
            if min(px) < 0:
                raise Rejected("OUTSIDE_VIEWPORT")
            state = self.observe(self.app.observe(px))
            node = self.target(state, args)
            if state["ui"]["hit"] != node["node"]:
                raise Rejected("COVERED_TARGET")
        self.snapshot = None
        self.inputs += 1
        details = self.app.execute(name, args, state, node)
        if "dragUncertain" in details:
            return {**details, "inputs": self.inputs}
        if details.get("failed"):
            self.active = False
            return details
        return {**self.publish(self.observe()), **details, "inputs": self.inputs}
