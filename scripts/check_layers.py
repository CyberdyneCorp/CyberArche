"""Fail when a crate depends on a workspace crate outside its layer's allowance."""

from __future__ import annotations

import json
import subprocess
import sys

ALLOWED: dict[str, set[str]] = {
    "cyberarche-domain": set(),
    "cyberarche-application": {"cyberarche-domain"},
    "cyberarche-crdt": {"cyberarche-application", "cyberarche-domain"},
    "cyberarche-platform": {"cyberarche-application"},
    "cyberarche-postgres": {"cyberarche-application", "cyberarche-domain"},
    "cyberarche-providers": {"cyberarche-application", "cyberarche-domain"},
    "cyberarche-http": {"cyberarche-application", "cyberarche-domain"},
    "cyberarche-mcp": {"cyberarche-application", "cyberarche-domain"},
    "cyberarche-extraction": {"cyberarche-application", "cyberarche-domain"},
}


# The composition root connects all of them.
ALLOWED["cyberarche-server"] = set(ALLOWED)


def main() -> int:
    command = ["cargo", "metadata", "--format-version", "1", "--no-deps", "--locked"]
    packages = json.loads(subprocess.check_output(command))["packages"]
    members = {package["name"] for package in packages}
    problems = [f"{name}: add it to ALLOWED" for name in sorted(members - ALLOWED.keys())]
    for package in packages:
        # Tests may use any adapter, so development dependencies are exempt.
        built = [d["name"] for d in package["dependencies"] if d["kind"] != "dev"]
        used = members.intersection(built)
        extra = used - ALLOWED.get(package["name"], used)
        problems += [f"{package['name']} must not depend on {name}" for name in sorted(extra)]
    print("\n".join(problems) or f"{len(members)} crates respect the layers")
    return int(bool(problems))


if __name__ == "__main__":
    sys.exit(main())
