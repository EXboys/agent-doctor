#!/usr/bin/env python3
"""See which recruiting step the current project is on."""

from __future__ import annotations

import argparse
import json
from pathlib import Path


def exists_any(root: Path, names: list[str]) -> str | None:
    for name in names:
        path = root / name
        if path.exists():
            return name
    return None


RESUME_SUFFIXES = {".md", ".txt", ".docx", ".pdf", ".doc"}


def list_files(folder: Path) -> list[str]:
    if not folder.is_dir():
        return []
    return sorted(path.name for path in folder.iterdir() if path.is_file())


def list_resumes(folder: Path) -> list[str]:
    if not folder.is_dir():
        return []
    return sorted(
        path.name
        for path in folder.iterdir()
        if path.is_file() and path.suffix.lower() in RESUME_SUFFIXES
    )


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--project", required=True)
    args = parser.parse_args()
    root = Path(args.project)

    request = exists_any(root, ["岗位需求.md", "招聘/需求单.md", "需求单.md"])
    jd = exists_any(root, ["jd-待审.md", "JD.md", "招聘/jd-待审.md", "jd-已审.md"])
    resumes = list_resumes(root / "resumes") or list_resumes(root / "招聘" / "resumes")
    ledger = exists_any(root, ["招聘台账.md", "招聘/台账.md"])
    drafts = list_files(root / "草稿") or list_files(root / "招聘" / "草稿")
    interviews = list_files(root / "面试") or list_files(root / "招聘" / "面试")
    reviews = list_files(root / "复盘") or list_files(root / "招聘" / "复盘")
    shortlist = exists_any(root, ["筛选清单.md", "招聘/筛选清单.md"])
    jd_pending = bool(jd and "待审" in jd)

    if not request and not jd and not resumes:
        stage = "还没有材料"
        next_step = "把岗位需求或简历放进当前项目"
        gate = "无"
    elif request and not jd:
        stage = "需求已到，JD 未定"
        next_step = "先匹配 JD 库，命中后等人确认是否沿用"
        gate = "确认是否沿用库里的 JD"
    elif jd_pending:
        stage = "JD 待审"
        next_step = "等人审核 JD。简历可以先出推荐清单，但不能约面"
        gate = "JD 审核通过前不发布"
    elif jd and not resumes:
        stage = "JD 已备好，还没有简历"
        next_step = "把简历放进项目后再筛"
        gate = "无"
    elif resumes and not shortlist:
        stage = "简历已到，还没出筛选清单"
        next_step = "按 JD 筛简历，只推荐不淘汰"
        gate = "是否约面、是否淘汰等人确认"
    elif drafts:
        stage = "已有对外草稿"
        next_step = "等人看过草稿再决定发不发"
        gate = "确认前不发送"
    elif interviews:
        stage = "面试进行中"
        next_step = "整理要点或纪要，不改面试结论"
        gate = "录用由人决定"
    elif reviews:
        stage = "已有复盘"
        next_step = "改善建议等人确认后再执行"
        gate = "确认前不执行改善"
    else:
        stage = "筛选后待推进"
        next_step = "先确认谁进入面试，再写邀约草稿"
        gate = "是否安排面试等人确认"

    print(
        json.dumps(
            {
                "request": request,
                "jd": jd,
                "resumes": resumes,
                "ledger": ledger,
                "shortlist": shortlist,
                "drafts": drafts,
                "interviews": interviews,
                "reviews": reviews,
                "stage": stage,
                "next_step": next_step,
                "waiting_for": gate,
            },
            ensure_ascii=False,
            indent=2,
        )
    )


if __name__ == "__main__":
    main()
