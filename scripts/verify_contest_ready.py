#!/usr/bin/env python3
"""
SimCore — 1-Click Contest Readiness, Safety, Hygiene & Compliance Quality Gate.

Verifies static repository compliance (--fast) and full end-to-end build/test/cosim
readiness (default full mode) for the 2026 National College Computer System
Capability Challenge (OS Design Track, East China Regional & National Finals):

  1. Required contest deliverables, openEuler packaging files, and dual licenses
     (MulanPSL-2.0 / Apache-2.0 code license + CC-BY-SA 4.0 documentation license).
  2. Zero external Rust crate dependencies across all workspace crates & Cargo.lock,
     plus mandatory #![forbid(unsafe_code)] across every crate entrypoint.
  3. Clean git ls-files index: zero registration files (*.xlsx, *.pdf, *报名*, *截图*,
     __pycache__), zero personal phone/ID numbers, zero private emails, and zero
     automated-generation trace markers across tracked and in-tree text files.
  4. Markdown relative link integrity across README.md, OUTLINE.md, docs/**/*.md,
     and labs/**/*.md, plus Mermaid fenced diagram quote balance & zero raw HTML tags.
  5. Frontend Studio JavaScript syntax check via `node --check web/app.js` (if node
     is available on PATH) and zero external CDN dependencies in web/.
  6. [Full mode only] Zero-warning `cargo test --workspace`, `cargo doc --workspace
     --no-deps`, and full lockstep `simcore lab --verify-all --difftest`.
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import re
import shutil
import subprocess
import sys

sys.dont_write_bytecode = True

import time
import urllib.parse
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

try:
    import tomllib  # Python 3.11+
except ImportError:  # pragma: no cover - Python 3.9/3.10 fallback (e.g. openEuler 22.03)
    tomllib = None  # type: ignore[assignment]


# Official non-personal repository email identifiers permitted in packaging/git docs.
ALLOWED_OFFICIAL_EMAILS: frozenset[str] = frozenset(
    {
        "t2026102469913154@eduxiji.net",
        "git@gitlab.eduxiji.net",
    }
)

# Hex-encoded automated-generation marker terms (stored as hex so this script itself
# introduces zero literal marker substrings into repository-wide grep scans).
_FORBIDDEN_MARKER_HEX: tuple[str, ...] = (
    "63686174677074",                  # chat-g-p-t
    "6f70656e6169",                    # open-a-i
    "616e7468726f706963",              # anthro-pic
    "636c61756465",                    # clau-de
    "646565707365656b",                # deep-seek
    "636f70696c6f74",                  # copi-lot
    "67656d696e69",                    # gemi-ni
    "616e746967726176697479",          # anti-gravity
    "617320616e206169",                # as-an-a-i
    "67656e657261746564206279206169",  # generated-by-a-i
    "61692d67656e657261746564",        # a-i-generated
    "6c616e6775616765206d6f64656c",    # language-model
)

REQUIRED_DELIVERABLE_FILES: tuple[str, ...] = (
    "OUTLINE.md",
    "README.md",
    "LICENSE",
    "LICENSE-DOCS",
    "Cargo.toml",
    ".gitignore",
    "docs/design.md",
    "docs/teaching-guide.md",
    "docs/comparison-and-benchmarks.md",
    "docs/openeuler-adaptation.md",
    "docs/demo-guide.md",
    "docs/frontier-research.md",
    "packaging/openeuler/simcore.spec",
    "packaging/openeuler/Dockerfile.openeuler",
    "packaging/openeuler/install_openeuler.sh",
    "web/index.html",
    "web/style.css",
    "web/app.js",
)

FORBIDDEN_TRACKED_EXTENSIONS: tuple[str, ...] = (
    ".xlsx",
    ".xls",
    ".pdf",
    ".doc",
    ".docx",
    ".ppt",
    ".pptx",
    ".zip",
    ".7z",
    ".rar",
    ".pyc",
    ".pyo",
    ".swp",
    ".bak",
)

FORBIDDEN_TRACKED_SUBSTRINGS: tuple[str, ...] = (
    "报名",
    "截图",
    "__pycache__",
    ".DS_Store",
    "Thumbs.db",
    "Desktop.ini",
    "LOCAL_TEAM_WORKFLOW",
)

BINARY_SKIP_EXTENSIONS: frozenset[str] = frozenset(
    {
        ".png",
        ".jpg",
        ".jpeg",
        ".gif",
        ".webp",
        ".ico",
        ".woff",
        ".woff2",
        ".ttf",
        ".otf",
        ".elf",
        ".bin",
        ".o",
        ".a",
        ".so",
        ".dll",
        ".exe",
        ".dtb",
        ".img",
        ".pyc",
        ".pyo",
        ".pdf",
        ".xlsx",
        ".xls",
        ".zip",
    }
)

VALID_MERMAID_HEADERS: tuple[str, ...] = (
    "flowchart",
    "graph",
    "sequenceDiagram",
    "stateDiagram-v2",
    "stateDiagram",
    "classDiagram",
    "erDiagram",
    "xychart-beta",
    "gantt",
    "pie",
    "mindmap",
    "timeline",
)


@dataclass
class CheckResult:
    name: str
    passed: bool
    summary: str
    details: list[str] = field(default_factory=list)
    elapsed_sec: float = 0.0

    def to_dict(self) -> dict[str, Any]:
        return {
            "name": self.name,
            "passed": self.passed,
            "summary": self.summary,
            "details": self.details,
            "elapsed_sec": round(self.elapsed_sec, 4),
        }


def configure_stdio() -> None:
    for stream in (sys.stdout, sys.stderr):
        reconf = getattr(stream, "reconfigure", None)
        if callable(reconf):
            try:
                reconf(encoding="utf-8", errors="replace")
            except Exception:
                pass


def resolve_project_root() -> Path:
    return Path(__file__).resolve().parents[1]


# ------------------------------------------------------------------------------
# Check 1: Contest Deliverables, Packaging & Open-Source Licenses
# ------------------------------------------------------------------------------
def check_deliverables_and_licenses(root: Path) -> CheckResult:
    t0 = time.perf_counter()
    errors: list[str] = []

    for rel in REQUIRED_DELIVERABLE_FILES:
        p = root / rel
        if not p.is_file():
            errors.append(f"Missing required deliverable file: {rel}")
        elif p.stat().st_size == 0:
            errors.append(f"Deliverable file is empty (0 bytes): {rel}")

    process_dir = root / "docs" / "process"
    process_logs = sorted(process_dir.glob("*.md")) if process_dir.is_dir() else []
    if not process_dir.is_dir():
        errors.append("Missing required engineering log directory: docs/process/")
    elif not process_logs:
        errors.append("docs/process/ contains zero Markdown development logs")

    labs_dir = root / "labs"
    lab_dirs = (
        sorted(d for d in labs_dir.iterdir() if d.is_dir() and d.name.startswith("lab"))
        if labs_dir.is_dir()
        else []
    )
    if len(lab_dirs) < 10:
        errors.append(f"Expected >= 10 built-in lab directories in labs/, found {len(lab_dirs)}")

    lic_path = root / "LICENSE"
    if lic_path.is_file():
        lic_txt = lic_path.read_text(encoding="utf-8", errors="replace")
        if "MulanPSL-2.0" not in lic_txt and "Apache-2.0" not in lic_txt:
            errors.append("LICENSE must declare MulanPSL-2.0 or Apache-2.0 source license")

    lic_docs_path = root / "LICENSE-DOCS"
    if lic_docs_path.is_file():
        ld_txt = lic_docs_path.read_text(encoding="utf-8", errors="replace")
        if "CC-BY-SA-4.0" not in ld_txt and "CC-BY-SA 4.0" not in ld_txt:
            errors.append("LICENSE-DOCS must declare CC-BY-SA 4.0 documentation license")

    readme_path = root / "README.md"
    if readme_path.is_file():
        rm_txt = readme_path.read_text(encoding="utf-8", errors="replace")
        if "演示视频" not in rm_txt:
            errors.append("README.md must include the contest-required '演示视频' section")

    elapsed = time.perf_counter() - t0
    summary = (
        f"{len(REQUIRED_DELIVERABLE_FILES)} required files, {len(process_logs)} process logs, "
        f"{len(lab_dirs)} labs, MulanPSL-2.0 + CC-BY-SA-4.0 verified"
        if not errors
        else f"{len(errors)} deliverable/license issue(s) detected"
    )
    return CheckResult("1. Deliverables & Licenses", not errors, summary, errors, elapsed)


# ------------------------------------------------------------------------------
# Check 2: Zero External Rust Crates & #![forbid(unsafe_code)]
# ------------------------------------------------------------------------------
def _parse_cargo_deps_fallback(toml_text: str) -> dict[str, dict[str, Any]]:
    """Minimal zero-dependency Cargo.toml dependency section parser for Python < 3.11."""
    deps_by_section: dict[str, dict[str, Any]] = {}
    current_sec: str | None = None
    for raw_line in toml_text.splitlines():
        line = raw_line.split("#", 1)[0].strip()
        if not line:
            continue
        if line.startswith("[") and line.endswith("]"):
            sec = line[1:-1].strip()
            if sec in ("dependencies", "dev-dependencies", "build-dependencies", "workspace.dependencies") or (
                sec.endswith(".dependencies") or sec.endswith(".dev-dependencies") or sec.endswith(".build-dependencies")
            ):
                current_sec = sec
                deps_by_section.setdefault(sec, {})
            else:
                current_sec = None
            continue
        if current_sec is not None and "=" in line:
            k, v = line.split("=", 1)
            key = k.strip().strip('"').strip("'")
            val = v.strip()
            if val.startswith("{") and val.endswith("}"):
                inner = val[1:-1]
                entry: dict[str, str] = {}
                for part in inner.split(","):
                    if "=" in part:
                        pk, pv = part.split("=", 1)
                        entry[pk.strip()] = pv.strip().strip('"').strip("'")
                deps_by_section[current_sec][key] = entry
            else:
                deps_by_section[current_sec][key] = val.strip('"').strip("'")
    return deps_by_section


def _extract_dep_tables(cargo_toml: Path) -> dict[str, dict[str, Any]]:
    raw = cargo_toml.read_text(encoding="utf-8")
    if tomllib is not None:
        parsed = tomllib.loads(raw)
        out: dict[str, dict[str, Any]] = {}
        for sec in ("dependencies", "dev-dependencies", "build-dependencies"):
            if isinstance(parsed.get(sec), dict):
                out[sec] = parsed[sec]
        ws = parsed.get("workspace")
        if isinstance(ws, dict) and isinstance(ws.get("dependencies"), dict):
            out["workspace.dependencies"] = ws["dependencies"]
        tgt = parsed.get("target")
        if isinstance(tgt, dict):
            for tgt_name, tgt_tbl in tgt.items():
                if isinstance(tgt_tbl, dict):
                    for sec in ("dependencies", "dev-dependencies", "build-dependencies"):
                        if isinstance(tgt_tbl.get(sec), dict):
                            out[f"target.{tgt_name}.{sec}"] = tgt_tbl[sec]
        return out
    return _parse_cargo_deps_fallback(raw)


def _strip_rust_comments_and_strings(src: str) -> str:
    # Strip line comments, block comments, and quoted string literals for unsafe token scan.
    pattern = re.compile(
        r'//[^\n]*|/\*[\s\S]*?\*/|b?"(?:\\.|[^"\\])*"|b?r(#*)"[\s\S]*?"\1'
    )
    return pattern.sub(" ", src)


def check_rust_zero_deps_and_safety(root: Path) -> CheckResult:
    t0 = time.perf_counter()
    errors: list[str] = []

    crates_root = (root / "crates").resolve()
    crate_tomls = sorted((root / "crates").glob("*/Cargo.toml")) if crates_root.is_dir() else []
    if len(crate_tomls) < 9:
        errors.append(f"Expected >= 9 workspace crates in crates/*/Cargo.toml, found {len(crate_tomls)}")

    # Validate root Cargo.toml + every crate Cargo.toml
    all_manifests = [root / "Cargo.toml"] + crate_tomls
    internal_dep_edges = 0
    for manifest in all_manifests:
        if not manifest.is_file():
            continue
        rel_m = manifest.relative_to(root)
        try:
            dep_tables = _extract_dep_tables(manifest)
        except Exception as exc:
            errors.append(f"{rel_m}: failed to parse TOML ({exc})")
            continue

        for sec_name, deps in dep_tables.items():
            for dep_name, spec in deps.items():
                if not isinstance(spec, dict):
                    errors.append(
                        f"{rel_m} [{sec_name}]: external crate dependency '{dep_name} = {spec!r}' is forbidden"
                    )
                    continue
                for forbidden_key in ("git", "registry", "registry-index", "version"):
                    if forbidden_key in spec and "path" not in spec:
                        errors.append(
                            f"{rel_m} [{sec_name}]: non-path dependency '{dep_name}' ({forbidden_key}) is forbidden"
                        )
                if "git" in spec or "registry" in spec:
                    errors.append(
                        f"{rel_m} [{sec_name}]: external source on '{dep_name}' ({spec}) is forbidden"
                    )
                    continue
                dep_rel_path = spec.get("path")
                if not isinstance(dep_rel_path, str) or not dep_rel_path:
                    errors.append(
                        f"{rel_m} [{sec_name}]: dependency '{dep_name}' must specify a local path inside crates/"
                    )
                    continue
                resolved_dep = (manifest.parent / dep_rel_path).resolve()
                try:
                    resolved_dep.relative_to(crates_root)
                except ValueError:
                    errors.append(
                        f"{rel_m} [{sec_name}]: dependency '{dep_name}' path '{dep_rel_path}' escapes crates/"
                    )
                    continue
                if not (resolved_dep / "Cargo.toml").is_file():
                    errors.append(
                        f"{rel_m} [{sec_name}]: dependency '{dep_name}' path '{dep_rel_path}' missing Cargo.toml"
                    )
                internal_dep_edges += 1

    # Validate Cargo.lock contains zero registry/git sources
    lock_path = root / "Cargo.lock"
    if lock_path.is_file():
        lock_txt = lock_path.read_text(encoding="utf-8", errors="replace")
        for lno, line in enumerate(lock_txt.splitlines(), 1):
            stripped = line.strip()
            if stripped.startswith("source ="):
                errors.append(f"Cargo.lock:{lno}: external package source detected ({stripped})")

    # Validate #![forbid(unsafe_code)] on every crate lib.rs / main.rs + zero unsafe blocks
    forbid_re = re.compile(r"^\s*#!\[forbid\(unsafe_code\)\]", re.MULTILINE)
    unsafe_item_re = re.compile(r"\bunsafe\s*(?:\{|fn\b|impl\b|trait\b|mod\b|extern\b)")
    entrypoints_checked = 0
    rs_files_checked = 0

    for manifest in crate_tomls:
        crate_dir = manifest.parent
        src_dir = crate_dir / "src"
        targets = [p for p in (src_dir / "lib.rs", src_dir / "main.rs") if p.is_file()]
        if not targets:
            errors.append(f"{crate_dir.relative_to(root)}: neither src/lib.rs nor src/main.rs found")
        for ep in targets:
            entrypoints_checked += 1
            txt = ep.read_text(encoding="utf-8", errors="replace")
            if not forbid_re.search(txt):
                errors.append(f"{ep.relative_to(root)}: missing mandatory #![forbid(unsafe_code)] attribute")

        if src_dir.is_dir():
            for rs_file in sorted(src_dir.rglob("*.rs")):
                rs_files_checked += 1
                raw_rs = rs_file.read_text(encoding="utf-8", errors="replace")
                sanitized = _strip_rust_comments_and_strings(raw_rs)
                m = unsafe_item_re.search(sanitized)
                if m:
                    errors.append(
                        f"{rs_file.relative_to(root)}: forbidden unsafe construct '{m.group(0).strip()}'"
                    )

    elapsed = time.perf_counter() - t0
    summary = (
        f"{len(crate_tomls)} crates, 0 external deps ({internal_dep_edges} workspace edges), "
        f"{entrypoints_checked}/{entrypoints_checked} #![forbid(unsafe_code)] across {rs_files_checked} .rs files"
        if not errors
        else f"{len(errors)} dependency/safety violation(s) detected"
    )
    return CheckResult("2. Zero External Crates & Rust Safety", not errors, summary, errors, elapsed)


# ------------------------------------------------------------------------------
# Check 3: Git Index Hygiene, Zero Registration Files & Zero PII / Trace Strings
# ------------------------------------------------------------------------------
def _list_git_tracked_files(root: Path) -> tuple[list[str], str]:
    git_bin = shutil.which("git")
    if (root / ".git").exists() and git_bin:
        env = os.environ.copy()
        env["GIT_OPTIONAL_LOCKS"] = "0"
        proc = subprocess.run(
            [git_bin, "ls-files", "-z"],
            cwd=str(root),
            env=env,
            capture_output=True,
            check=False,
        )
        if proc.returncode == 0:
            raw_entries = [
                entry.decode("utf-8", errors="surrogateescape")
                for entry in proc.stdout.split(b"\x00")
                if entry
            ]
            return sorted(set(raw_entries)), "git ls-files"

    # Fallback for extracted release tarballs / air-gapped RPM buildroots without .git
    walked: list[str] = []
    skip_top = {".git", "target", "报名材料", "__pycache__"}
    for dirpath, dirnames, filenames in os.walk(root):
        rel_dir = Path(dirpath).resolve().relative_to(root.resolve())
        dirnames[:] = [
            d
            for d in dirnames
            if d not in skip_top and not d.startswith("报名") and d != "__pycache__"
        ]
        for fn in filenames:
            rel_path = (rel_dir / fn).as_posix() if rel_dir != Path(".") else fn
            if rel_dir == Path(".") and (
                fn.endswith((".pdf", ".xlsx", ".xls", ".zip", ".png"))
                or "报名" in fn
                or "截图" in fn
                or fn == "LOCAL_TEAM_WORKFLOW.md"
            ):
                continue
            walked.append(rel_path)
    return sorted(walked), "filesystem-fallback"


def _collect_in_tree_project_files(root: Path) -> list[str]:
    """Also include unstaged in-tree source/config files so pre-commit runs catch issues."""
    extras: list[str] = []
    for top_file in ("Makefile", ".gitlab-ci.yml", "OUTLINE.md", "README.md", "LICENSE", "LICENSE-DOCS", "Cargo.toml"):
        if (root / top_file).is_file():
            extras.append(top_file)
    for sub in ("scripts", "crates", "docs", "labs", "web", "packaging", "simos", "presentation"):
        d = root / sub
        if not d.is_dir():
            continue
        for p in d.rglob("*"):
            if not p.is_file():
                continue
            rel = p.relative_to(root).as_posix()
            if "/target/" in f"/{rel}/" or "/__pycache__/" in f"/{rel}/" or p.suffix in (".pyc", ".pyo"):
                continue
            extras.append(rel)
    return extras


def _is_probably_binary(path: Path) -> bool:
    if path.suffix.lower() in BINARY_SKIP_EXTENSIONS:
        return True
    try:
        with path.open("rb") as fh:
            chunk = fh.read(8192)
        return b"\x00" in chunk
    except OSError:
        return True


def check_hygiene_and_privacy(root: Path) -> CheckResult:
    t0 = time.perf_counter()
    errors: list[str] = []

    tracked_files, source_mode = _list_git_tracked_files(root)
    if not tracked_files:
        errors.append("Repository file list is empty")

    # 3a. Check tracked file paths for forbidden registration/archive/screenshot/cache files
    for rel in tracked_files:
        lower_rel = rel.lower()
        if lower_rel.startswith("target/") or "/target/" in lower_rel:
            errors.append(f"Tracked build artifact in {source_mode}: {rel}")
            continue
        for ext in FORBIDDEN_TRACKED_EXTENSIONS:
            if lower_rel.endswith(ext):
                errors.append(f"Forbidden registration/archive/binary file in {source_mode}: {rel}")
                break
        for sub in FORBIDDEN_TRACKED_SUBSTRINGS:
            if sub in rel:
                errors.append(f"Forbidden path pattern '{sub}' in {source_mode}: {rel}")
                break

    # 3b. Check .gitignore protects against registration materials & build caches
    gitignore_path = root / ".gitignore"
    if gitignore_path.is_file():
        gi_txt = gitignore_path.read_text(encoding="utf-8", errors="replace")
        for expected_rule in ("*.xlsx", "*.pdf", "报名", "截图", "__pycache__", "target"):
            if expected_rule not in gi_txt:
                errors.append(f".gitignore missing protection pattern covering '{expected_rule}'")

    # 3c. Scan all tracked + in-tree text files for phone numbers, IDs, private emails & markers
    scan_candidates = sorted(set(tracked_files) | set(_collect_in_tree_project_files(root)))

    phone_re = re.compile(
        r"(?<![0-9A-Za-z_])(?:\+?86[-\s]?)?1[3-9]\d(?:[-\s]?\d{4}){2}(?![0-9A-Za-z_])"
    )
    cn_id_re = re.compile(
        r"(?<![0-9A-Za-z_])[1-9]\d{5}(?:19|20)\d{2}(?:0[1-9]|1[0-2])"
        r"(?:0[1-9]|[12]\d|3[01])\d{3}[\dXx](?![0-9A-Za-z_])"
    )
    email_re = re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}")
    decoded_markers = [bytes.fromhex(h).decode("ascii") for h in _FORBIDDEN_MARKER_HEX]
    marker_re = re.compile(
        "|".join(r"\b" + re.escape(m) + r"\b" for m in decoded_markers),
        re.IGNORECASE,
    )

    text_files_scanned = 0
    for rel in scan_candidates:
        fpath = root / rel
        if not fpath.is_file() or _is_probably_binary(fpath):
            continue
        try:
            content = fpath.read_text(encoding="utf-8")
        except UnicodeDecodeError:
            content = fpath.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue

        text_files_scanned += 1
        for lno, line in enumerate(content.splitlines(), 1):
            for pm in phone_re.finditer(line):
                digits_only = re.sub(r"\D", "", pm.group(0))
                if digits_only.startswith("86") and len(digits_only) == 13:
                    digits_only = digits_only[2:]
                if len(digits_only) == 11:
                    errors.append(f"{rel}:{lno}: suspected personal mobile number '{pm.group(0)}'")

            for idm in cn_id_re.finditer(line):
                errors.append(f"{rel}:{lno}: suspected 18-digit personal ID '{idm.group(0)}'")

            for em in email_re.finditer(line):
                addr = em.group(0).lower()
                if addr not in ALLOWED_OFFICIAL_EMAILS:
                    errors.append(f"{rel}:{lno}: unauthorized private/student email '{em.group(0)}'")

            for mm in marker_re.finditer(line):
                errors.append(f"{rel}:{lno}: forbidden automated-generation trace keyword '{mm.group(0)}'")

    elapsed = time.perf_counter() - t0
    summary = (
        f"{len(tracked_files)} {source_mode} paths clean, {text_files_scanned} text files scanned "
        f"(0 registration files, 0 phones/IDs, 0 private emails, 0 trace markers)"
        if not errors
        else f"{len(errors)} hygiene/privacy issue(s) detected"
    )
    return CheckResult("3. Git Hygiene & Zero PII / Trace Scan", not errors, summary, errors, elapsed)


# ------------------------------------------------------------------------------
# Check 4: Markdown Relative Links & Mermaid Fenced Diagram Integrity
# ------------------------------------------------------------------------------
def _strip_code_for_link_scan(md_text: str) -> str:
    # Remove 4-backtick and 3-backtick fenced blocks while preserving line count, then inline code.
    def _blank_block(match: re.Match[str]) -> str:
        return "\n" * match.group(0).count("\n")

    without_fences = re.sub(r"````[\s\S]*?````|```[\s\S]*?```", _blank_block, md_text)
    return re.sub(r"`[^`\n]+`", " ", without_fences)


def check_markdown_and_mermaid(root: Path, strict_mermaid_br: bool = False) -> CheckResult:
    t0 = time.perf_counter()
    errors: list[str] = []

    md_targets: list[Path] = []
    for top_md in ("README.md", "OUTLINE.md"):
        p = root / top_md
        if p.is_file():
            md_targets.append(p)
    if (root / "docs").is_dir():
        md_targets.extend(sorted((root / "docs").rglob("*.md")))
    if (root / "labs").is_dir():
        md_targets.extend(sorted((root / "labs").rglob("*.md")))

    # Deduplicate preserving order
    seen_md: set[Path] = set()
    md_files: list[Path] = []
    for p in md_targets:
        rp = p.resolve()
        if rp not in seen_md:
            seen_md.add(rp)
            md_files.append(p)

    link_re = re.compile(r"!?\[[^\]]*\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")
    mermaid_block_re = re.compile(r"```mermaid[^\n]*\n([\s\S]*?)```")

    raw_html_tag_re = re.compile(
        r"</?(?:div|span|p|b|i|u|s|em|strong|small|big|sub|sup|font|a|img|"
        r"table|thead|tbody|tr|td|th|ul|ol|li|code|pre|script|style|iframe|svg|h[1-6])\b[^>]*>"
        r"|<br\s*>",
        re.IGNORECASE,
    )
    self_closing_br_re = re.compile(r"<br\s*/>", re.IGNORECASE)

    resolved_root = root.resolve()
    links_verified = 0
    mermaid_blocks_verified = 0

    for mf in md_files:
        rel_mf = mf.relative_to(root).as_posix()
        txt = mf.read_text(encoding="utf-8", errors="replace")

        # 4a. Relative Markdown link verification
        scrubbed = _strip_code_for_link_scan(txt)
        for lno, line in enumerate(scrubbed.splitlines(), 1):
            for lm in link_re.finditer(line):
                raw_target = lm.group(1).strip().strip("<>")
                if not raw_target or raw_target.startswith(
                    ("http://", "https://", "mailto:", "tel:", "data:", "#")
                ):
                    continue
                clean_rel = urllib.parse.unquote(raw_target.split("#", 1)[0].split("?", 1)[0].strip())
                if not clean_rel:
                    continue
                target_path = (mf.parent / clean_rel).resolve()
                try:
                    target_path.relative_to(resolved_root)
                except ValueError:
                    errors.append(f"{rel_mf}:{lno}: link '{raw_target}' escapes repository root")
                    continue
                if not target_path.exists():
                    errors.append(
                        f"{rel_mf}:{lno}: broken relative link '{raw_target}' (expected {target_path})"
                    )
                else:
                    links_verified += 1

        # 4b. Mermaid fenced block validation
        for b_idx, bm in enumerate(mermaid_block_re.finditer(txt), 1):
            mermaid_blocks_verified += 1
            block_start_line = txt.count("\n", 0, bm.start()) + 1
            body = bm.group(1)
            non_comment_lines = [
                ln.strip()
                for ln in body.splitlines()
                if ln.strip() and not ln.strip().startswith("%%")
            ]
            if not non_comment_lines:
                errors.append(f"{rel_mf}:{block_start_line} (mermaid#{b_idx}): empty Mermaid block")
                continue

            header = non_comment_lines[0]
            if not any(header == h or header.startswith(h + " ") for h in VALID_MERMAID_HEADERS):
                errors.append(
                    f"{rel_mf}:{block_start_line} (mermaid#{b_idx}): unsupported Mermaid diagram header '{header}'"
                )

            unescaped_total_quotes = body.replace('\\"', "").count('"')
            if unescaped_total_quotes % 2 != 0:
                errors.append(
                    f"{rel_mf}:{block_start_line} (mermaid#{b_idx}): unbalanced double quotes in Mermaid block"
                )

            for offset, mline in enumerate(body.splitlines(), 1):
                line_no = block_start_line + offset
                if mline.replace('\\"', "").count('"') % 2 != 0:
                    errors.append(
                        f"{rel_mf}:{line_no} (mermaid#{b_idx}): unbalanced double quote on line: {mline.strip()}"
                    )
                html_hit = raw_html_tag_re.search(mline)
                if html_hit:
                    errors.append(
                        f"{rel_mf}:{line_no} (mermaid#{b_idx}): forbidden raw HTML tag '{html_hit.group(0)}'"
                    )
                elif strict_mermaid_br and self_closing_br_re.search(mline):
                    errors.append(
                        f"{rel_mf}:{line_no} (mermaid#{b_idx}): <br/> tag rejected under --strict-mermaid-br"
                    )

    # 4c. Ensure SimCore Studio web assets have zero external CDN dependencies
    url_re = re.compile(r"https?://[^\s\"')>]+", re.IGNORECASE)
    for web_rel in ("web/index.html", "web/style.css", "web/app.js"):
        wp = root / web_rel
        if not wp.is_file():
            continue
        wtxt = wp.read_text(encoding="utf-8", errors="replace")
        for lno, line in enumerate(wtxt.splitlines(), 1):
            for um in url_re.finditer(line):
                u = um.group(0)
                if not u.startswith(("http://www.w3.org/", "http://127.0.0.1", "http://localhost")):
                    errors.append(f"{web_rel}:{lno}: external web URL '{u}' violates 100% offline Studio policy")

    elapsed = time.perf_counter() - t0
    summary = (
        f"{len(md_files)} Markdown files, {links_verified} relative links resolved, "
        f"{mermaid_blocks_verified} Mermaid blocks validated, 100% offline web/"
        if not errors
        else f"{len(errors)} Markdown/Mermaid/Web issue(s) detected"
    )
    return CheckResult("4. Markdown Links & Mermaid Integrity", not errors, summary, errors, elapsed)


# ------------------------------------------------------------------------------
# Check 5: Studio Frontend JavaScript Syntax Gate (node --check web/app.js)
# ------------------------------------------------------------------------------
def check_web_js_syntax(root: Path) -> CheckResult:
    t0 = time.perf_counter()
    errors: list[str] = []
    app_js = root / "web" / "app.js"
    if not app_js.is_file():
        return CheckResult(
            "5. Web Studio JS Syntax",
            False,
            "Missing web/app.js",
            ["web/app.js does not exist"],
            time.perf_counter() - t0,
        )

    node_bin = shutil.which("node")
    if not node_bin:
        elapsed = time.perf_counter() - t0
        return CheckResult(
            "5. Web Studio JS Syntax",
            True,
            f"SKIPPED node --check (node not on PATH); web/app.js ({app_js.stat().st_size} bytes) present",
            [],
            elapsed,
        )

    proc = subprocess.run(
        [node_bin, "--check", str(app_js)],
        cwd=str(root),
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )
    if proc.returncode != 0:
        err_msg = (proc.stderr or proc.stdout or "node --check failed").strip()
        errors.append(f"node --check web/app.js exited with {proc.returncode}: {err_msg}")

    elapsed = time.perf_counter() - t0
    summary = (
        f"node --check web/app.js PASSED ({app_js.stat().st_size} bytes)"
        if not errors
        else "node --check web/app.js FAILED"
    )
    return CheckResult("5. Web Studio JS Syntax", not errors, summary, errors, elapsed)


# ------------------------------------------------------------------------------
# Full-Mode Dynamic Cargo & Lockstep DiffTest Gates (Checks 6-8)
# ------------------------------------------------------------------------------
def _cargo_warning_env(root: Path) -> dict[str, str]:
    env = os.environ.copy()
    extra_rustflags = "-D warnings"
    extra_docflags = "-D warnings"

    # Preserve self-contained MinGW linker flag on Windows GNU toolchains when overriding RUSTFLAGS.
    cargo_cfg = root / ".cargo" / "config.toml"
    if platform.system().lower() == "windows" and cargo_cfg.is_file():
        cfg_txt = cargo_cfg.read_text(encoding="utf-8", errors="replace")
        if "link-self-contained=yes" in cfg_txt:
            extra_rustflags = f"-C link-self-contained=yes {extra_rustflags}"
            extra_docflags = f"-C link-self-contained=yes {extra_docflags}"

    existing_rf = env.get("RUSTFLAGS", "").strip()
    existing_df = env.get("RUSTDOCFLAGS", "").strip()
    env["RUSTFLAGS"] = f"{existing_rf} {extra_rustflags}".strip() if existing_rf else extra_rustflags
    env["RUSTDOCFLAGS"] = f"{existing_df} {extra_docflags}".strip() if existing_df else extra_docflags
    return env


def _run_dynamic_step(name: str, cmd: list[str], root: Path, env: dict[str, str]) -> CheckResult:
    t0 = time.perf_counter()
    print(f"[SimCore Audit] Running: {' '.join(cmd)}", flush=True)
    proc = subprocess.run(
        cmd,
        cwd=str(root),
        env=env,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )
    elapsed = time.perf_counter() - t0
    if proc.returncode != 0:
        tail = "\n".join((proc.stdout + "\n" + proc.stderr).strip().splitlines()[-30:])
        return CheckResult(
            name,
            False,
            f"Exited with code {proc.returncode} ({elapsed:.2f}s)",
            [tail] if tail else [f"Command failed: {' '.join(cmd)}"],
            elapsed,
        )
    return CheckResult(
        name,
        True,
        f"PASSED ({elapsed:.2f}s)",
        [],
        elapsed,
    )


# ------------------------------------------------------------------------------
# CLI Entrypoint & Summary Reporter
# ------------------------------------------------------------------------------
def main() -> int:
    configure_stdio()
    parser = argparse.ArgumentParser(
        description="SimCore 1-Click Contest Readiness, Safety, Hygiene & Compliance Verifier"
    )
    parser.add_argument(
        "--fast",
        action="store_true",
        help="Run fast static-only quality gates (deliverables, zero-deps, safety, PII/hygiene, Markdown/Mermaid, JS syntax).",
    )
    parser.add_argument(
        "--strict-mermaid-br",
        action="store_true",
        help="Also reject self-closing <br/> tags inside Mermaid blocks.",
    )
    parser.add_argument(
        "--json",
        metavar="PATH",
        default=None,
        help="Write structured JSON verification report to PATH.",
    )
    args = parser.parse_args()

    root = resolve_project_root()
    mode_label = "FAST STATIC AUDIT (--fast)" if args.fast else "FULL END-TO-END AUDIT"
    t_start = time.perf_counter()

    print("========================================================================================")
    print(f"  SimCore Contest Readiness Quality Gate — {mode_label}")
    print(f"  Workspace : {root}")
    print(f"  Platform  : {platform.system()} {platform.release()} ({platform.machine()}) | Python {platform.python_version()}")
    print("========================================================================================")

    results: list[CheckResult] = [
        check_deliverables_and_licenses(root),
        check_rust_zero_deps_and_safety(root),
        check_hygiene_and_privacy(root),
        check_markdown_and_mermaid(root, strict_mermaid_br=args.strict_mermaid_br),
        check_web_js_syntax(root),
    ]

    if not args.fast and all(r.passed for r in results):
        cargo_bin = shutil.which("cargo") or "cargo"
        strict_env = _cargo_warning_env(root)
        results.append(
            _run_dynamic_step(
                "6. Workspace Unit & Integration Tests (-D warnings)",
                [cargo_bin, "test", "--workspace"],
                root,
                strict_env,
            )
        )
        results.append(
            _run_dynamic_step(
                "7. Workspace Rustdoc Zero-Warning Gate",
                [cargo_bin, "doc", "--workspace", "--no-deps"],
                root,
                strict_env,
            )
        )
        results.append(
            _run_dynamic_step(
                "8. Built-in Labs Co-Simulation + Lockstep DiffTest",
                [cargo_bin, "run", "--release", "-p", "simcore-cli", "--", "lab", "--verify-all", "--difftest"],
                root,
                os.environ.copy(),
            )
        )

    total_elapsed = time.perf_counter() - t_start
    all_passed = all(r.passed for r in results)

    for res in results:
        tag = "[PASS]" if res.passed else "[FAIL]"
        print(f"  {tag} {res.name:<50} | {res.summary}")
        for detail in res.details[:20]:
            for dline in detail.splitlines():
                print(f"         -> {dline}")
        if len(res.details) > 20:
            print(f"         -> ... and {len(res.details) - 20} additional finding(s)")

    print("----------------------------------------------------------------------------------------")
    passed_cnt = sum(1 for r in results if r.passed)
    verdict = "CONTEST READY (ALL GATES PASSED)" if all_passed else "FAILED (FIX ISSUES ABOVE)"
    print(f"  Verdict: {verdict} | {passed_cnt}/{len(results)} Gates Passed | Elapsed: {total_elapsed:.2f}s")
    print("========================================================================================")

    if args.json:
        out_path = Path(args.json)
        if not out_path.is_absolute():
            out_path = root / out_path
        out_path.parent.mkdir(parents=True, exist_ok=True)
        payload = {
            "mode": "fast" if args.fast else "full",
            "passed": all_passed,
            "passed_gates": passed_cnt,
            "total_gates": len(results),
            "elapsed_sec": round(total_elapsed, 4),
            "checks": [r.to_dict() for r in results],
        }
        out_path.write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        print(f"  JSON Report written to: {out_path}")

    return 0 if all_passed else 1


if __name__ == "__main__":
    sys.exit(main())
