#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""A workflow called by another gets no more rights than its caller grants: GitHub refuses
to start the whole run of the caller otherwise, before any job, and the run of a release
learns of it only when the tag is pushed. tests/check.sh runs this.

    tests/workflow_permissions.py [WORKFLOW_DIR]
"""

import sys
from pathlib import Path

import yaml

LEVELS = {"none": 0, "read": 1, "write": 2}
WORKFLOWS = Path(__file__).resolve().parent.parent / ".github" / "workflows"


def scopes(permissions):
    """The scopes of a permissions block, with their levels; a missing scope has none."""
    if isinstance(permissions, str):
        level = LEVELS["read" if permissions == "read-all" else "write"]
        return lambda scope: level
    granted = {scope: LEVELS[level] for scope, level in (permissions or {}).items()}
    return lambda scope: granted.get(scope, 0)


def problems(directory):
    found = []
    workflows = {path.name: yaml.safe_load(path.read_text()) for path in sorted(directory.glob("*.yml"))}
    for name, workflow in workflows.items():
        for job_name, job in (workflow.get("jobs") or {}).items():
            uses = job.get("uses", "")
            if not uses.startswith("./.github/workflows/"):
                continue
            called = workflows.get(Path(uses).name)
            if called is None:
                found.append(f"{name}: job {job_name} calls {uses}, which does not exist")
                continue
            granted = scopes(job.get("permissions", workflow.get("permissions")))
            for called_name, called_job in (called.get("jobs") or {}).items():
                wanted = called_job.get("permissions", called.get("permissions"))
                if isinstance(wanted, str):
                    # read-all or write-all: every scope, which only the same grant covers.
                    if wanted != job.get("permissions", workflow.get("permissions")):
                        found.append(f"{name}: job {job_name} grants {Path(uses).name} less than its job {called_name} wants")
                    continue
                for scope, level in (wanted or {}).items():
                    if LEVELS[level] > granted(scope):
                        found.append(
                            f"{name}: job {job_name} grants {Path(uses).name} no '{scope}: {level}', "
                            f"which its job {called_name} wants"
                        )
    return found


def main():
    directory = Path(sys.argv[1]) if len(sys.argv) > 1 else WORKFLOWS
    found = problems(directory)
    for problem in found:
        print(problem, file=sys.stderr)
    sys.exit(1 if found else 0)


if __name__ == "__main__":
    main()
