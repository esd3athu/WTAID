#!/usr/bin/env python3
"""Fail when a dependency uses a license outside the allowlist.

The Windows runtime graph is the one that ships, so filter to it. Build and
development dependencies are included by Cargo metadata and are checked too.
"""

import json
import re
import subprocess
import sys

ALLOWED = {
    "0BSD",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "BSL-1.0",
    "CC0-1.0",
    "ISC",
    "LLVM-exception",
    "MIT",
    "MPL-2.0",
    "OFL-1.1",
    "Ubuntu-font-1.0",
    "Unicode-3.0",
    "Unlicense",
    "Zlib",
}


def main() -> int:
    meta = json.loads(
        subprocess.check_output(
            [
                "cargo",
                "metadata",
                "--format-version",
                "1",
                "--filter-platform",
                "x86_64-pc-windows-msvc",
            ],
            text=True,
        )
    )
    bad = []
    for package in meta["packages"]:
        if package["source"] is None:
            continue  # workspace member
        expression = package.get("license") or "NOASSERTION"
        identifiers = set(re.findall(r"[A-Za-z0-9.+-]+", expression))
        unknown = identifiers - {"OR", "AND", "WITH"} - ALLOWED
        if unknown:
            bad.append(
                f"{package['name']} {package['version']}: {expression} "
                f"(unknown: {', '.join(sorted(unknown))})"
            )
    if bad:
        print("Disallowed dependency licenses:", file=sys.stderr)
        print("\n".join(bad), file=sys.stderr)
        return 1
    print("All dependency licenses are on the allowlist.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
