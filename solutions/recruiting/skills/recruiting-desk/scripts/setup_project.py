#!/usr/bin/env python3
"""Copy default recruiting rules into the current project if missing."""

from __future__ import annotations

import argparse
import shutil
from pathlib import Path

HERE = Path(__file__).resolve().parents[1]


def copy_missing(src: Path, dest: Path) -> list[str]:
    written = []
    dest.mkdir(parents=True, exist_ok=True)
    for path in src.rglob("*"):
        if not path.is_file():
            continue
        target = dest / path.relative_to(src)
        if target.exists():
            continue
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(path, target)
        written.append(str(target))
    return written


def project_is_empty(project: Path) -> bool:
    markers = ["岗位需求.md", "jd-待审.md", "招聘台账.md"]
    if any((project / name).exists() for name in markers):
        return False
    resumes = project / "resumes"
    if resumes.is_dir() and any(resumes.iterdir()):
        return False
    return True


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--project", required=True)
    parser.add_argument("--sample", action="store_true")
    args = parser.parse_args()
    project = Path(args.project)
    wiki = project / ".agent-doctor" / "knowledge" / "wiki"
    written = []
    written += copy_missing(HERE / "references", wiki)
    written += copy_missing(HERE / "assets" / "jd-library", wiki / "jd-library")
    for folder in ["resumes", "草稿", "面试", "复盘"]:
        (project / folder).mkdir(parents=True, exist_ok=True)
    sample = HERE / "assets" / "sample-project"
    placed_sample = False
    if args.sample and sample.is_dir() and project_is_empty(project):
        written += copy_missing(sample, project)
        placed_sample = True
    ledger = project / "招聘台账.md"
    if not ledger.exists():
        template = HERE / "assets" / "templates" / "招聘台账.md"
        if template.is_file():
            shutil.copy2(template, ledger)
            written.append(str(ledger))
    if placed_sample:
        print("当前项目是空的，已放入开箱样例。你可以直接说第一句。")
    elif written:
        print("已放入当前项目的规则和空台账。")
    else:
        print("当前项目里已有规则，没有覆盖。")
    for item in written:
        print(item)


if __name__ == "__main__":
    main()
