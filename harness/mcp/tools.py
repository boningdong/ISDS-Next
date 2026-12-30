"""Single source for JSON Schema discovery and strict argument validation."""

import re
from ..controller import Rejected


def choice(*values):
    return dict(type="string", enum=values)


def integer(low, high):
    return dict(type="integer", minimum=low, maximum=high)


def token(length):
    return dict(type="string", pattern=f"^[0-9a-f]{{{length}}}$")


IDENTITY = dict(runId=token(32), generation=integer(1, 2**31 - 1))
CURRENT = dict(**IDENTITY, snapshot=token(24))
FRACTION = dict(type="number", minimum=0, maximum=0.99999)
TOOLS = {
    "start": (
        "Start a private packaged window. Optionally open generated replay.",
        {"replay?": {"type": "boolean"}},
    ),
    "status": ("Read lifecycle and current run identity.", {}),
    "restart": (
        "Close normally, reopen this disposable profile and invalidate references.",
        {**IDENTITY, "replay?": {"type": "boolean"}},
    ),
    "stop": ("Confirm owner close and retire this disposable run.", IDENTITY),
    "snapshot": (
        "Get fresh controls, opaque refs, logical bounds and visible text.",
        IDENTITY,
    ),
    "find": (
        "Filter current controls by literal name or ID.",
        dict(**IDENTITY, text=dict(type="string", minLength=1, maxLength=128)),
    ),
    "screenshot": ("Return the native client PNG and a fresh snapshot.", CURRENT),
    "resize": (
        "Set logical viewport dimensions.",
        dict(**CURRENT, width=integer(360, 1550), height=integer(340, 950)),
    ),
    "pointer": (
        "Target current ref. x,y are fractions of bounds; drag and resize_drag require toX,toY. resize_drag resizes a 1440x900 canvas window during capture. up/down scroll.",
        {
            **CURRENT,
            "ref": token(24),
            "action": choice("click", "hover", "drag", "resize_drag", "up", "down"),
            **{k + "?": FRACTION for k in ("x", "y", "toX", "toY")},
        },
    ),
    "keyboard": (
        "Send one allowlisted key to current focus.",
        dict(
            **CURRENT,
            key=choice(
                "Tab",
                "Return",
                "Escape",
                "space",
                "Left",
                "Right",
                "Up",
                "Down",
                "Home",
                "End",
                "c",
                "m",
                "d",
                "4",
                "n",
            ),
        ),
    ),
    "prepare_dialog": (
        "Prepare one offline recording picker reply before opening a file.",
        dict(**CURRENT, selection=choice("fixture", "cancel", "invalid")),
    ),
    "diagnostics": ("Verify WebKit process and simulator recordings.", CURRENT),
    "list_artifacts": ("List retained artifacts of this run.", IDENTITY),
    "cancel_close": (
        "Rehearse owner close and cancel the native confirmation.",
        CURRENT,
    ),
    "recover": (
        "Inject one disposable failure or reload.",
        dict(**CURRENT, action=choice("crash", "reload", "finalization")),
    ),
}


def catalog(recovery):
    return {
        "desktop_" + name: dict(
            name="desktop_" + name,
            description=description,
            inputSchema=dict(
                type="object",
                additionalProperties=False,
                properties={key.rstrip("?"): value for key, value in fields.items()},
                required=[key for key in fields if not key.endswith("?")],
            ),
        )
        for name, (description, fields) in TOOLS.items()
        if recovery or name != "recover"
    }


def validate(tool, args):
    schema = tool["inputSchema"]
    if (
        type(args) is not dict
        or not set(schema["required"]) <= args.keys() <= schema["properties"].keys()
    ):
        raise Rejected("INVALID_ARGUMENTS")
    for key, value in args.items():
        rule = schema["properties"][key]
        valid = (
            type(value)
            in {
                "integer": (int,),
                "number": (int, float),
                "string": (str,),
                "boolean": (bool,),
            }[rule["type"]]
        )
        if valid and "minimum" in rule:
            valid = rule["minimum"] <= value <= rule["maximum"]
        if valid and "enum" in rule:
            valid = value in rule["enum"]
        if valid and "pattern" in rule:
            valid = re.fullmatch(rule["pattern"], value) is not None
        if valid and "minLength" in rule:
            valid = rule["minLength"] <= len(value) <= rule["maxLength"]
        if not valid:
            raise Rejected("INVALID_ARGUMENTS")
    if tool["name"] == "desktop_pointer":
        expected = (
            {"toX", "toY"} if args["action"] in ("drag", "resize_drag") else set()
        )
        if args.keys() & {"toX", "toY"} != expected:
            raise Rejected("INVALID_DRAG")
