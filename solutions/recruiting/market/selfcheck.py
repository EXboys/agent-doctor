#!/usr/bin/env python3
"""Check the recruiting-desk market pack."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILLS = [
    "recruiting-desk",
    "recruiting-intake",
    "recruiting-jd",
    "recruiting-screen",
    "recruiting-outreach",
    "recruiting-followup",
    "recruiting-interview",
    "recruiting-review",
]


def fail(message: str) -> None:
    print(f"FAIL {message}")
    sys.exit(1)


def run_json(script: Path, args: list[str]) -> dict:
    result = subprocess.run(
        [sys.executable, str(script), *args],
        check=False,
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        fail(f"{script.name} exited {result.returncode}: {result.stderr}")
    try:
        return json.loads(result.stdout)
    except json.JSONDecodeError:
        fail(f"{script.name} did not print JSON")
        raise


def skill_roots(path: Path) -> list[Path]:
    if (path / "SKILL.md").is_file():
        return [path]
    found = []
    for child in path.iterdir():
        if not child.is_dir():
            continue
        if (child / "SKILL.md").is_file():
            found.append(child)
            continue
        for inner in child.iterdir():
            if inner.is_dir() and (inner / "SKILL.md").is_file():
                found.append(inner)
    return found


def main() -> None:
    for skill in SKILLS:
        skill_md = ROOT / "skills" / skill / "SKILL.md"
        if not skill_md.is_file():
            fail(f"missing {skill}/SKILL.md")
        text = skill_md.read_text(encoding="utf-8")
        if not text.startswith("---"):
            fail(f"{skill} missing frontmatter")
        if "name:" not in text or "description:" not in text:
            fail(f"{skill} missing name or description")

    for required in [
        ROOT / "market" / "listing.json",
        ROOT / "market" / "详情页.md",
        ROOT / "market" / "安装说明.md",
        ROOT / "market" / "使用指引.md",
        ROOT / "market" / "常见问题.md",
        ROOT / "skills" / "recruiting-desk" / "scripts" / "match_jd.py",
        ROOT / "skills" / "recruiting-desk" / "scripts" / "screen.py",
        ROOT / "skills" / "recruiting-desk" / "scripts" / "resume_text.py",
        ROOT / "skills" / "recruiting-desk" / "scripts" / "check_jd.py",
        ROOT / "skills" / "recruiting-desk" / "scripts" / "pipeline.py",
        ROOT / "skills" / "recruiting-desk" / "scripts" / "setup_project.py",
        ROOT / "sample-project" / "岗位需求.md",
        ROOT / "sample-project" / "简历格式样例" / "张三.docx",
        ROOT / "sample-project" / "简历格式样例" / "张三.pdf",
        ROOT / "开箱.md",
    ]:
        if not required.is_file():
            fail(f"missing {required.relative_to(ROOT)}")

    listing = json.loads((ROOT / "market" / "listing.json").read_text(encoding="utf-8"))
    if listing.get("slug") != "recruiting-desk" or listing.get("kind") != "pack":
        fail("listing slug/kind")

    desk = ROOT / "skills" / "recruiting-desk" / "scripts"
    sample = ROOT / "sample-project"
    matched = run_json(
        desk / "match_jd.py",
        ["--request", str(sample / "岗位需求.md"), "--library", str(ROOT / "skills" / "recruiting-desk" / "assets" / "jd-library")],
    )
    if not matched.get("matched") or matched.get("best", {}).get("title") != "Java 后端工程师":
        fail("java request should match Java JD")

    product = run_json(
        desk / "match_jd.py",
        ["--request", str(sample / "岗位需求-产品经理.md"), "--library", str(ROOT / "skills" / "recruiting-desk" / "assets" / "jd-library")],
    )
    if product.get("best", {}).get("title") != "产品经理":
        fail("product request should match 产品经理")

    screened = run_json(
        desk / "screen.py",
        ["--jd", str(sample / "jd-待审.md"), "--resumes", str(sample / "resumes")],
    )
    grades = {row["name"]: row for row in screened.get("candidates", [])}
    if grades.get("张三", {}).get("grade") != "建议约面":
        fail("张三 should be 建议约面")
    if grades.get("李四", {}).get("grade") != "建议再看":
        fail("李四 should be 建议再看")
    if "mysql" in grades.get("李四", {}).get("overlap", []) or "redis" in grades.get("李四", {}).get("overlap", []):
        fail("李四 negated MySQL/Redis should not count as overlap")
    if grades.get("王五", {}).get("grade") != "信息不全待补充":
        fail("王五 should be 信息不全待补充")
    if "13812345678" in json.dumps(screened, ensure_ascii=False):
        fail("phone should be masked")

    formatted = run_json(
        desk / "screen.py",
        ["--jd", str(sample / "jd-待审.md"), "--resumes", str(sample / "简历格式样例")],
    )
    files = {row["file"]: row for row in formatted.get("candidates", [])}
    for name in ["张三.docx", "张三.pdf"]:
        row = files.get(name)
        if not row or row.get("read_error") or row.get("grade") != "建议约面":
            fail(f"{name} should be readable and 建议约面")

    checked = run_json(desk / "check_jd.py", ["--jd", str(sample / "jd-待审.md")])
    if not checked.get("ok"):
        fail("sample JD should pass check")

    piped = run_json(desk / "pipeline.py", ["--project", str(sample)])
    if piped.get("stage") != "JD 待审":
        fail("sample project should wait on JD review")

    with tempfile.TemporaryDirectory() as tmp:
        empty = Path(tmp) / "empty-project"
        empty.mkdir()
        setup = subprocess.run(
            [
                sys.executable,
                str(desk / "setup_project.py"),
                "--project",
                str(empty),
                "--sample",
            ],
            check=False,
            capture_output=True,
            text=True,
        )
        if setup.returncode != 0 or not (empty / "岗位需求.md").is_file():
            fail("empty project should receive the sample")

    zip_path = ROOT / "dist" / "recruiting-desk-1.2.0.zip"
    desk_zip = ROOT / "dist" / "recruiting-desk.zip"
    if zip_path.is_file():
        with zipfile.ZipFile(zip_path) as archive:
            names = archive.namelist()
            if any(name.startswith("/") or ".." in Path(name).parts for name in names):
                fail("zip path traversal")
            if "recruiting-desk/SKILL.md" not in names:
                fail("pack zip missing recruiting-desk/SKILL.md at first level")
            if not any(name.endswith("sample-project/岗位需求.md") for name in names):
                fail("pack zip missing sample project")
            if any(".agent-doctor/skills/" in name for name in names):
                fail("pack zip should not ship stale sample skills")
        with tempfile.TemporaryDirectory() as tmp:
            extracted = Path(tmp)
            with zipfile.ZipFile(zip_path) as archive:
                archive.extractall(extracted)
            found = {path.name for path in skill_roots(extracted)}
            if found != set(SKILLS):
                fail(f"client zip install would miss skills: {sorted(found)}")
    if desk_zip.is_file():
        with zipfile.ZipFile(desk_zip) as archive:
            names = archive.namelist()
            if "recruiting-desk/SKILL.md" not in names:
                fail("client zip must contain recruiting-desk/SKILL.md")
            if "recruiting-desk/assets/sample-project/岗位需求.md" not in names:
                fail("desk skill zip must carry the sample project")

    print("RESULT: PASS")


if __name__ == "__main__":
    main()
