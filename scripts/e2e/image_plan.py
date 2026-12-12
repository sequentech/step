# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Which images a Robot run needs, from the resolved Compose configuration.

docker compose config --format json | image_plan.py MODE SERVICE...

The run starts the given services and everything they depend on. Each of those
services either builds its image here, reuses an image another service builds
(the same name: never pulled, must be present), or runs a published image that
is pulled. Base images of the builds are only needed while building.

MODE is one of: saved (the images to build, save and check), buildable (one
service that builds each saved image), pulled (the services to pull) or plan
(all three, for the log).
"""

import json
import sys


def closure(services, requested):
    found, pending = [], list(requested)
    while pending:
        name = pending.pop(0)
        if name in found:
            continue
        if name not in services:
            raise KeyError(f"Compose has no service {name!r}")
        found.append(name)
        pending += list(services[name].get("depends_on") or {})
    return found


def plan(services, requested):
    started = closure(services, requested)
    builders = {}
    for name, service in services.items():
        if service.get("build"):
            builders.setdefault(service["image"], []).append(name)
    built, reused, pulled = {}, {}, {}
    for name in started:
        image = services[name]["image"]
        if services[name].get("build"):
            built[name] = image
        elif image in builders:
            reused[name] = image
        else:
            pulled[name] = image
    saved = sorted(set(built.values()) | set(reused.values()))
    buildable = []
    for image in saved:
        mine = [name for name in builders[image] if name in started]
        buildable.append((mine or builders[image])[0])
    return {"started": started, "built": built, "reused": reused, "pulled": pulled,
            "saved": saved, "buildable": buildable}  # fmt: skip


def describe(result):
    def listing(items):
        return ", ".join(f"{name} ({image})" for name, image in sorted(items.items())) or "none"

    return "\n".join([
        f"Built here, or loaded from the build job: {listing(result['built'])}",
        f"Reusing a built image: {listing(result['reused'])}",
        f"Pulled: {listing(result['pulled'])}",
    ])  # fmt: skip


def main(arguments, stdin=sys.stdin):
    if len(arguments) < 1 or arguments[0] not in ("saved", "buildable", "pulled", "plan"):
        print(__doc__.strip().splitlines()[2], file=sys.stderr)
        return 2
    result = plan(json.load(stdin)["services"], arguments[1:])
    if arguments[0] == "plan":
        print(describe(result))
    else:
        for item in sorted(result["pulled"]) if arguments[0] == "pulled" else result[arguments[0]]:
            print(item)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
