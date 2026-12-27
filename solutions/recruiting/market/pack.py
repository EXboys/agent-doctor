#!/usr/bin/env python3
"""Assemble the recruiting-desk market packages."""

from __future__ import annotations

import hashlib
import json
import shutil
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
VERSION = "1.2.0"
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


def copy_file(src: Path, dest: Path) -> None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src, dest)


def copy_tree(src: Path, dest: Path) -> None:
    if dest.exists():
        shutil.rmtree(dest)
    shutil.copytree(src, dest)


def sync_skill_files() -> None:
    desk = ROOT / "skills" / "recruiting-desk"
    copy_file(desk / "scripts" / "match_jd.py", ROOT / "skills" / "recruiting-intake" / "scripts" / "match_jd.py")
    copy_file(desk / "scripts" / "check_jd.py", ROOT / "skills" / "recruiting-jd" / "scripts" / "check_jd.py")
    copy_file(desk / "scripts" / "screen.py", ROOT / "skills" / "recruiting-screen" / "scripts" / "screen.py")
    copy_file(desk / "scripts" / "resume_text.py", ROOT / "skills" / "recruiting-screen" / "scripts" / "resume_text.py")
    copy_tree(desk / "scripts" / "vendor", ROOT / "skills" / "recruiting-screen" / "scripts" / "vendor")
    copy_tree(ROOT / "sample-project", desk / "assets" / "sample-project")
    sample_wiki = ROOT / "sample-project" / ".agent-doctor" / "knowledge" / "wiki"
    if sample_wiki.exists():
        shutil.rmtree(sample_wiki)
    shutil.copytree(ROOT / "knowledge" / "wiki", sample_wiki)
    stale_skills = ROOT / "sample-project" / ".agent-doctor" / "skills"
    if stale_skills.exists():
        shutil.rmtree(stale_skills)
    copy_tree(ROOT / "sample-project", desk / "assets" / "sample-project")


def zip_dir(src: Path, zip_path: Path, arc_root: str | None) -> None:
    zip_path.parent.mkdir(parents=True, exist_ok=True)
    if zip_path.exists():
        zip_path.unlink()
    with zipfile.ZipFile(zip_path, "w", zipfile.ZIP_DEFLATED) as archive:
        for path in sorted(src.rglob("*")):
            if not path.is_file() or path.name == ".DS_Store":
                continue
            rel = path.relative_to(src).as_posix()
            archive.write(path, f"{arc_root}/{rel}" if arc_root else rel)


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    digest.update(path.read_bytes())
    return digest.hexdigest()


def main() -> None:
    sync_skill_files()
    dist = ROOT / "dist"
    if dist.exists():
        shutil.rmtree(dist)
    dist.mkdir()

    skill_manifest = []
    for skill in SKILLS:
        zip_path = dist / "skills" / f"{skill}.zip"
        zip_dir(ROOT / "skills" / skill, zip_path, skill)
        skill_manifest.append(
            {
                "id": skill,
                "version": VERSION,
                "sha256": sha256(zip_path),
                "artifact": f"skills/{skill}.zip",
            }
        )

    desk_zip = dist / "recruiting-desk.zip"
    shutil.copy2(dist / "skills" / "recruiting-desk.zip", desk_zip)

    stage = dist / "stage"
    if stage.exists():
        shutil.rmtree(stage)
    stage.mkdir()
    for skill in SKILLS:
        shutil.copytree(ROOT / "skills" / skill, stage / skill)
    shutil.copytree(ROOT / "sample-project", stage / "sample-project")
    shutil.copytree(ROOT / "knowledge", stage / "knowledge")
    (stage / "market").mkdir()
    for name in ["listing.json", "详情页.md", "安装说明.md", "使用指引.md", "常见问题.md"]:
        copy_file(ROOT / "market" / name, stage / "market" / name)
    copy_file(ROOT / "开箱.md", stage / "开箱.md")

    manifest = {
        "slug": "recruiting-desk",
        "version": VERSION,
        "kind": "pack",
        "artifact": {
            "url": f"recruiting-desk-{VERSION}.zip",
            "sha256": "",
            "skillZip": "recruiting-desk.zip",
            "skillSha256": sha256(desk_zip),
        },
        "skills": skill_manifest,
    }
    (ROOT / "market" / "manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    pack_zip = dist / f"recruiting-desk-{VERSION}.zip"
    zip_dir(stage, pack_zip, None)
    manifest["artifact"]["sha256"] = sha256(pack_zip)
    (ROOT / "market" / "manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    (dist / f"recruiting-desk-{VERSION}.zip.sha256").write_text(
        sha256(pack_zip) + "\n", encoding="utf-8"
    )
    (dist / "recruiting-desk.zip.sha256").write_text(sha256(desk_zip) + "\n", encoding="utf-8")
    print(pack_zip)
    print(desk_zip)


if __name__ == "__main__":
    main()
