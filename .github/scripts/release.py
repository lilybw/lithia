#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""The steps of publish.yml that need more than a line of shell; each exits 1 when it refuses.

  release.py check --version V [--dry-run] [--waive-runs]
                                             is HEAD a release candidate for V? Writes tag, prerelease
                                             and previous to $GITHUB_OUTPUT when it is set
  release.py token --version V               refuses crates to publish that share a token, or a token
                                             not limited to publishing
  release.py publish --version V             publishes lithia-ecosystem, lithia-parsing, lithia-macro,
                                             then lithia-core, each with its own token, skipping what
                                             crates.io has
  release.py revoke                          revokes the crates' tokens, so they cannot publish again
  release.py notes --version V               prints V's section of CHANGELOG.md

A dry run turns the checks a finished release needs, but a trial does not, into warnings. Waiving the
runs lets a commit through before its nightly and extended runs have passed, not after one failed.
"""

from __future__ import annotations

import io
import json
import os
import re
import subprocess
import sys
import tomllib
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fault_injection  # noqa: E402  (beside this script)
import tla_fault_injection  # noqa: E402

ROOT: Path = Path(__file__).resolve().parents[2]
# In the order they are published; `lithia-core` is the library `lithia`.
# In the order they depend on each other: lithia-parsing reads lithia-ecosystem's views.
CRATES: list[str] = ["lithia-ecosystem", "lithia-parsing", "lithia-macro", "lithia-core"]
# The crates lithia-macro builds on, each at its own version, and how the workspace requires that version.
HELPERS: dict[str, str] = {"lithia-parsing": "={}", "lithia-ecosystem": "{}"}
# The secret, passed on under its own name, that holds each crate's stored token.
TOKENS: dict[str, str] = {
    "lithia-parsing": "CRATES_IO_LITHIA_PARSING",
    "lithia-ecosystem": "CRATES_IO_LITHIA_ECOSYSTEM",
    "lithia-macro": "CRATES_IO_LITHIA_MACRO",
    "lithia-core": "CRATES_IO_LITHIA_CORE",
}
API: str = "https://crates.io/api/v1"
AGENT: str = "lithia-release (https://github.com/lilybw/lithia)"
VERSION: re.Pattern[str] = re.compile(r"(\d+)\.(\d+)\.(\d+)(-[0-9A-Za-z]+(\.[0-9A-Za-z]+)*)?")
GENERATED_FAULT_SHARDS: int = 16


@dataclass
class Findings:
    """What a check found: refusals stop the release, warnings are reported."""

    refusals: list[str] = field(default_factory=list)
    warnings: list[str] = field(default_factory=list)

    def strict(self, ok: bool, message: str, dry_run: bool) -> None:
        """A rule a release must meet and a dry run only reports."""
        if not ok:
            (self.warnings if dry_run else self.refusals).append(message)

    def hard(self, ok: bool, message: str) -> None:
        """A rule even a dry run must meet."""
        if not ok:
            self.refusals.append(message)


def request(method: str, url: str, token: str | None = None) -> tuple[int, str]:
    """The status and body of an HTTP request; a status of 0 means no answer."""
    headers: dict[str, str] = {"User-Agent": AGENT, "Accept": "application/json"}
    if token is not None:
        headers["Authorization"] = token
    req: urllib.request.Request = urllib.request.Request(url, method=method, headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=30) as response:
            return int(response.status), response.read().decode("utf-8", "replace")
    except urllib.error.HTTPError as error:
        return int(error.code), error.read().decode("utf-8", "replace")
    except urllib.error.URLError as error:
        return 0, str(error.reason)


def published(crate: str, version: str) -> bool:
    """Whether crates.io has `version` of `crate`."""
    status: int
    body: str
    status, body = request("GET", f"{API}/crates/{crate}/{version}")
    if status not in (200, 404):
        raise SystemExit(f"crates.io answered {status} for {crate} {version}: {body[:200]}")
    return status == 200


def on_crates_io(crate: str) -> tuple[str, str]:
    """The repository crates.io names for `crate`, and its newest version not yanked; ('', '') if it has none."""
    status: int
    body: str
    status, body = request("GET", f"{API}/crates/{crate}")
    if status == 404:
        return "", ""
    if status != 200:
        raise SystemExit(f"crates.io answered {status} for {crate}: {body[:200]}")
    answer: object = json.loads(body)
    info: dict[str, object] = table(answer, "crate")
    newest: str = ""
    versions: object = answer.get("versions", []) if isinstance(answer, dict) else []
    if isinstance(versions, list):
        for entry in versions:
            if isinstance(entry, dict) and not entry.get("yanked") and isinstance(entry.get("num"), str):
                newest = str(entry["num"])
                break
    return str(info.get("repository") or ""), newest


def git(*args: str) -> str:
    return subprocess.run(["git", *args], cwd=ROOT, capture_output=True, encoding="utf-8", check=True).stdout.strip()


def gh_json(path: str) -> dict[str, object]:
    out: str = subprocess.run(
        ["gh", "api", path], cwd=ROOT, capture_output=True, encoding="utf-8", check=True,
    ).stdout
    value: object = json.loads(out)
    return value if isinstance(value, dict) else {}


def runs_on(sha: str) -> list[dict[str, object]]:
    """The workflow runs GitHub has for `sha`."""
    repo: str = os.environ.get("GITHUB_REPOSITORY", "lilybw/lithia")
    runs: object = gh_json(f"repos/{repo}/actions/runs?head_sha={sha}&per_page=100").get("workflow_runs", [])
    return [r for r in runs if isinstance(r, dict)] if isinstance(runs, list) else []


def full_extended(run: dict[str, object]) -> bool:
    """Whether an extended run ran, and passed, every job, cargo-mutants' shards included."""
    repo: str = os.environ.get("GITHUB_REPOSITORY", "lilybw/lithia")
    jobs: object = gh_json(f"repos/{repo}/actions/runs/{run['id']}/jobs?per_page=100").get("jobs", [])
    listed: list[dict[str, object]] = [j for j in jobs if isinstance(j, dict)] if isinstance(jobs, list) else []
    shards: int = sum(1 for j in listed if str(j.get("name", "")).startswith("cargo-mutants (shard "))
    return shards == GENERATED_FAULT_SHARDS and all(j.get("conclusion") in ("success", "skipped") for j in listed)


def manifest() -> dict[str, object]:
    with open(ROOT / "Cargo.toml", "rb") as f:
        return tomllib.load(f)


def table(value: object, key: str) -> dict[str, object]:
    found: object = value.get(key, {}) if isinstance(value, dict) else {}
    return found if isinstance(found, dict) else {}


def metadata() -> dict[str, dict[str, object]]:
    """`cargo metadata`'s entry for each published crate."""
    out: str = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"],
        cwd=ROOT, capture_output=True, encoding="utf-8", check=True,
    ).stdout
    packages: object = json.loads(out).get("packages", [])
    listed: list[object] = packages if isinstance(packages, list) else []
    return {str(p["name"]): p for p in listed if isinstance(p, dict) and p.get("name") in CRATES}


def versions(version: str, packages: dict[str, dict[str, object]]) -> dict[str, str]:
    """The version each crate publishes: the release's, or a helper's own from its Cargo.toml."""
    return {crate: str(packages.get(crate, {}).get("version", "")) if crate in HELPERS else version for crate in CRATES}


def changelog_section(base: str) -> tuple[str, str]:
    """The heading of `base`'s section in CHANGELOG.md, and its text."""
    text: str = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
    found: re.Match[str] | None = re.search(rf"^## {re.escape(base)}\b.*$", text, re.M)
    if found is None:
        return "", ""
    rest: str = text[found.end():]
    following: re.Match[str] | None = re.search(r"^## ", rest, re.M)
    return found.group(0), rest[: following.start() if following else len(rest)].strip()


def check(version: str, dry_run: bool, waive_runs: bool) -> int:
    findings: Findings = Findings()
    parsed: re.Match[str] | None = VERSION.fullmatch(version)
    if parsed is None:
        print(f"refused: `{version}` is not a version such as 1.0.0 or 1.0.0-rc.1")
        return 1
    base: str = ".".join(parsed.group(i) for i in (1, 2, 3))
    prerelease: bool = parsed.group(4) is not None
    ref: str = os.environ.get("GITHUB_REF", "refs/heads/" + git("rev-parse", "--abbrev-ref", "HEAD"))
    sha: str = os.environ.get("GITHUB_SHA") or git("rev-parse", "HEAD")
    findings.hard(ref == "refs/heads/nightly", f"run from `nightly`, not `{ref}`: a release candidate is a nightly commit")

    packages: dict[str, dict[str, object]] = metadata()
    own: dict[str, str] = versions(version, packages)
    for crate in CRATES:
        found: object = packages.get(crate, {}).get("version")
        if crate in HELPERS:
            findings.hard(VERSION.fullmatch(own[crate]) is not None, f"Cargo.toml gives {crate} no version")
        else:
            findings.hard(found == version, f"Cargo.toml says {crate} {found}, not {version}: commit the version first")
        findings.strict(packages.get(crate, {}).get("publish") is None,
                        f"Cargo.toml keeps {crate} from being published (`publish`)", dry_run)
    deps: dict[str, object] = table(table(manifest(), "workspace"), "dependencies")
    pin: object = table(deps, "lithia-macro").get("version")
    findings.hard(pin == f"={version}", f"lithia-macro is pinned to {pin!r}, not \"={version}\"")
    findings.hard(table(deps, "lithia").get("version") == version, f"the workspace's lithia dependency is not {version}")
    for helper, form in HELPERS.items():
        required: object = table(deps, helper).get("version")
        findings.hard(required == form.format(own[helper]),
                      f"the workspace requires {helper} {required!r}, not {form.format(own[helper])!r}")

    repository: str = str(table(table(manifest(), "workspace"), "package").get("repository", ""))
    newest_of: dict[str, str] = {}
    for crate in CRATES:
        theirs: str
        newest: str
        theirs, newest = on_crates_io(crate)
        findings.hard(not newest or theirs.rstrip("/") == repository.rstrip("/"),
                      f"crates.io's `{crate}` is another project ({theirs or 'no repository'}); "
                      "publish under another package name, or have its owners add you")
        newest_of[crate] = newest
    previous: str = newest_of["lithia-core"]
    tag: str = f"v{version}"
    findings.hard(not git("ls-remote", "--tags", "origin", f"refs/tags/{tag}"), f"the tag {tag} exists already")
    on_crates: dict[str, bool] = {crate: published(crate, own[crate]) for crate in CRATES}
    engine: list[str] = [crate for crate in CRATES if crate not in HELPERS]
    findings.hard(not all(on_crates[crate] for crate in engine), f"crates.io has {version} of {' and '.join(engine)} already")
    for crate in engine:
        if on_crates[crate] and not all(on_crates[c] for c in engine):
            findings.warnings.append(f"crates.io has {crate} {version} already: publishing resumes after it")
    # A helper crates.io has at its version is skipped, so its sources must be what crates.io has.
    for helper in HELPERS:
        if not (on_crates[helper] and previous):
            continue
        if not git("tag", "--list", f"v{previous}"):
            findings.warnings.append(f"no tag v{previous}, so whether {helper} changed since it is not known")
            continue
        sources: str = Path(str(packages[helper]["manifest_path"])).parent.relative_to(ROOT).as_posix()
        findings.hard(not git("diff", "--name-only", f"v{previous}", "HEAD", "--", sources),
                      f"{helper} changed since v{previous}, but crates.io has its {own[helper]} already: raise its version")

    heading: str
    heading, _ = changelog_section(base)
    findings.strict(bool(heading), f"CHANGELOG.md has no `## {base}` section", dry_run)
    findings.strict(prerelease or "unreleased" not in heading,
                    f"CHANGELOG.md still calls {base} unreleased: give its heading the date", dry_run)
    spec: Path = ROOT / f"docs/spec/LITHIA_design_spec_v{base}.md"
    findings.strict(spec.is_file() and spec.with_suffix(".pdf").is_file(),
                    f"no {spec.relative_to(ROOT).as_posix()} with its PDF", dry_run)
    readme: str = (ROOT / "README.md").read_text(encoding="utf-8")
    findings.strict("not on crates.io" not in readme, "README.md still says lithia is not on crates.io", dry_run)
    disabled: list[fault_injection.DisabledPart | tla_fault_injection.DisabledPart] = [
        *fault_injection.DISABLED, *tla_fault_injection.DISABLED,
    ]
    for entry in disabled:
        findings.strict(False, f"the FI tests of {entry.part} are disabled: {entry.reason}", dry_run)

    runs: list[dict[str, object]] = runs_on(sha)
    nightly_ok: bool = any(r.get("name") == "nightly" and r.get("event") == "push" and r.get("conclusion") == "success"
                           for r in runs)
    extended: list[dict[str, object]] = [
        r for r in runs if r.get("name") == "extended" and r.get("event") in ("workflow_dispatch", "schedule")
        and r.get("conclusion") == "success"
    ]
    extended_ok: bool = any(full_extended(r) for r in extended)
    if waive_runs:
        failed: list[str] = sorted({str(r.get("name")) for r in runs
                                    if r.get("name") in ("nightly", "extended") and r.get("conclusion") == "failure"})
        findings.hard(not failed, f"`{'` and `'.join(failed)}` failed on {sha[:12]}: waiving the runs covers "
                      "runs not yet passed, not a failure")
        if not nightly_ok:
            findings.warnings.append(f"waived: no passing `nightly` run on {sha[:12]} yet")
        if not extended_ok:
            findings.warnings.append(f"waived: no full `extended` run passed on {sha[:12]} yet")
    else:
        findings.hard(nightly_ok, f"no passing `nightly` run on {sha[:12]}: it is not a release candidate")
        findings.strict(extended_ok, f"no full `extended` run, cargo-mutants included, passed on {sha[:12]}: "
                        "`gh workflow run extended.yml --ref nightly`, then run this again", dry_run)

    for warning in findings.warnings:
        print(f"::warning::{warning}")
    for refusal in findings.refusals:
        print(f"refused: {refusal}")
    output: str | None = os.environ.get("GITHUB_OUTPUT")
    if output:
        with open(output, "a", encoding="utf-8") as f:
            f.write(f"tag={tag}\nprerelease={'true' if prerelease else 'false'}\nprevious={previous}\n")
            for helper in HELPERS:
                short: str = helper.removeprefix("lithia-")
                f.write(f"{short}={own[helper]}\n{short}_previous={newest_of[helper]}\n")
    if findings.refusals:
        return 1
    kind: str = "release candidate" if prerelease else "release"
    print(f"{sha[:12]} is a {kind} for {version}" + (f", after {previous}" if previous else ", the first"))
    return 0


def token(version: str) -> int:
    own: dict[str, str] = versions(version, metadata())
    secrets: dict[str, str] = {crate: os.environ.get(TOKENS[crate], "") for crate in CRATES if not published(crate, own[crate])}
    missing: list[str] = [TOKENS[crate] for crate, secret in secrets.items() if not secret]
    if missing:
        print(f"refused: no {' or '.join(missing)} secret, in the repository or the `crates-io` environment")
        return 1
    if len(set(secrets.values())) < len(secrets):
        print("refused: the crates share a token; give each its own, limited to that crate")
        return 1
    status: int
    for crate, secret in secrets.items():
        # A token limited to publishing is refused by endpoints outside its scopes; a legacy token is not.
        # Its expiry stays unchecked: a scoped token cannot read its own metadata (RFC 2947).
        status, _ = request("GET", f"{API}/me", secret)
        if status == 200:
            print(f"refused: {TOKENS[crate]} can read /api/v1/me, so it is not limited to publishing; "
                  f"make one with only the publish-new and publish-update scopes, for {crate} alone")
            return 1
        if status not in (401, 403):
            print(f"refused: crates.io did not say whether {TOKENS[crate]}'s scopes are limited ({status})")
            return 1
    print("each crate has its own token, limited to the endpoints it was made for")
    return 0


def publish(version: str) -> int:
    own: dict[str, str] = versions(version, metadata())
    for crate in CRATES:
        if published(crate, own[crate]):
            print(f"{crate} {own[crate]} is on crates.io already; skipped")
            continue
        # A stored token is the crate's own; trusted publishing gives the job one token for all.
        secret: str = os.environ.get(TOKENS[crate]) or os.environ.get("CARGO_REGISTRY_TOKEN", "")
        if not secret:
            print(f"refused: no token for {crate}")
            return 1
        env: dict[str, str] = {k: v for k, v in os.environ.items() if k not in TOKENS.values()}
        env["CARGO_REGISTRY_TOKEN"] = secret
        print(f"publishing {crate} {own[crate]}", flush=True)
        done: subprocess.CompletedProcess[str] = subprocess.run(
            ["cargo", "publish", "-p", crate, "--locked"], cwd=ROOT, encoding="utf-8", env=env,
        )
        if done.returncode != 0:
            return 1
    return 0


def revoke() -> int:
    status: int
    body: str
    for crate, name in TOKENS.items():
        secret: str = os.environ.get(name, "")
        if not secret:
            print(f"{name} was not given; nothing to revoke")
            continue
        status, body = request("DELETE", f"{API}/tokens/current", secret)
        if status in (200, 204):
            print(f"{name} is revoked: store a new one for {crate}'s next release")
        else:
            print(f"::warning::{name} could not be revoked ({status}: {body[:200]}); revoke it on crates.io")
    return 0


def notes(version: str) -> int:
    parsed: re.Match[str] | None = VERSION.fullmatch(version)
    if parsed is None:
        return 1
    base: str = ".".join(parsed.group(i) for i in (1, 2, 3))
    text: str
    _, text = changelog_section(base)
    sources: str = "https://github.com/lilybw/lithia"
    print(f"lithia {version} on [crates.io](https://crates.io/crates/lithia-core/{version}), as `lithia-core`.\n\n{text}\n\n"
          f"[Design spec]({sources}/blob/v{version}/docs/spec/LITHIA_design_spec_v{base}.md)")
    return 0


def main(argv: list[str]) -> int:
    if isinstance(sys.stdout, io.TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")  # Windows consoles default to a code page
    command: str = argv[0] if argv else ""
    version: str = argv[argv.index("--version") + 1] if "--version" in argv[:-1] else ""
    if command == "check" and version:
        return check(version, "--dry-run" in argv, "--waive-runs" in argv)
    if command == "token" and version:
        return token(version)
    if command == "publish" and version:
        return publish(version)
    if command == "revoke":
        return revoke()
    if command == "notes" and version:
        return notes(version)
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
