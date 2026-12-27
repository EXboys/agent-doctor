#!/usr/bin/env python3
"""Score resumes against a JD. Recommend only; never reject."""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from resume_text import is_resume, name_of, read_resume

PHONE = re.compile(r"1[3-9]\d{9}")
EMAIL = re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}")
YEARS = re.compile(r"(\d+)\s*年")
TOKEN = re.compile(r"[\u4e00-\u9fff]{2,}|[A-Za-z][A-Za-z0-9.+#-]{1,}")
NEGATION = re.compile(r"(没|未|无|不会|不懂|缺少|还没|没有)")
EDU = [("博士", 3), ("硕士", 2), ("本科", 1), ("大专", 0)]
STOP = {
    "岗位",
    "要求",
    "负责",
    "工作",
    "以及",
    "或者",
    "进行",
    "相关",
    "能力",
    "经验",
    "以上",
    "优先",
    "本科",
    "专业",
    "计算机",
}


def mask(text: str) -> str:
    text = PHONE.sub(lambda m: m.group(0)[:3] + "****" + m.group(0)[-4:], text)
    return EMAIL.sub(lambda m: m.group(0)[0] + "***@" + m.group(0).split("@", 1)[1], text)


def years_of(text: str) -> int | None:
    found = [int(n) for n in YEARS.findall(text)]
    return max(found) if found else None


def edu_of(text: str) -> int | None:
    for label, rank in EDU:
        if label in text:
            return rank
    return None


def tokens(text: str) -> set[str]:
    return {t.lower() for t in TOKEN.findall(text)}


def sentences(text: str) -> list[str]:
    parts = re.split(r"[。！？\n；;]", text)
    return [part.strip() for part in parts if part.strip()]


def possessed_tokens(text: str) -> set[str]:
    owned: set[str] = set()
    for sentence in sentences(text):
        found = tokens(sentence)
        if NEGATION.search(sentence):
            continue
        owned |= found
    return owned


def required_skills(jd_text: str) -> list[str]:
    section = jd_text
    match = re.search(r"任职要求([\s\S]+?)(?:\n## |\Z)", jd_text)
    if match:
        section = match.group(1)
    skills = []
    for token in TOKEN.findall(section):
        low = token.lower()
        if low in STOP or YEARS.search(token):
            continue
        if re.fullmatch(r"[A-Za-z][A-Za-z0-9.+#-]{1,}", token) or token in {
            "本科",
            "硕士",
        }:
            if low not in skills:
                skills.append(low)
    return skills


def read_resumes(folder: Path) -> list[Path]:
    files = []
    for path in sorted(folder.iterdir()):
        if is_resume(path):
            files.append(path)
    return files


def grade(
    jd_years: int | None,
    resume_years: int | None,
    jd_edu: int | None,
    resume_edu: int | None,
    missing_skills: list[str],
    overlap: int,
    missing: bool,
) -> str:
    if missing:
        return "信息不全待补充"
    if jd_years and resume_years is not None and resume_years < jd_years:
        return "建议再看"
    if jd_edu is not None and resume_edu is not None and resume_edu < jd_edu:
        return "建议再看"
    if missing_skills:
        return "建议再看"
    if overlap >= 3:
        return "建议约面"
    return "建议再看"


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--jd", required=True)
    parser.add_argument("--resumes", required=True)
    args = parser.parse_args()

    jd_text = Path(args.jd).read_text(encoding="utf-8")
    jd_years = years_of(jd_text)
    jd_edu = edu_of(jd_text)
    must = required_skills(jd_text)
    rows = []
    for path in read_resumes(Path(args.resumes)):
        raw, read_error = read_resume(path)
        resume_years = years_of(raw)
        owned = possessed_tokens(raw)
        missing_skills = [skill for skill in must if skill not in owned and skill not in {"本科", "硕士"}]
        if "本科" in must and (edu_of(raw) is None or edu_of(raw) < 1):
            if edu_of(raw) is None and resume_years is None:
                missing_skills = missing_skills
            elif edu_of(raw) is None or edu_of(raw) < 1:
                missing_skills.append("本科")
        overlap_terms = sorted((tokens(jd_text) & owned) - STOP)
        missing = bool(read_error) or resume_years is None or len(raw.strip()) < 20
        evidence = []
        for sentence in sentences(raw):
            if NEGATION.search(sentence):
                continue
            if any(skill in sentence.lower() or skill in sentence for skill in must[:4]):
                evidence.append(mask(sentence)[:80])
        rows.append(
            {
                "file": path.name,
                "name": name_of(path, raw),
                "read_error": read_error,
                "years": resume_years,
                "education": next((label for label, rank in EDU if rank == edu_of(raw)), None),
                "overlap": overlap_terms[:10],
                "missing_skills": missing_skills,
                "evidence": evidence[:3],
                "grade": grade(
                    jd_years,
                    resume_years,
                    jd_edu,
                    edu_of(raw),
                    missing_skills,
                    len(overlap_terms),
                    missing,
                ),
                "preview": mask(raw.strip().splitlines()[0] if raw.strip() else path.stem),
                "contact": mask(" ".join(PHONE.findall(raw) + EMAIL.findall(raw))),
            }
        )
    order = {"建议约面": 0, "建议再看": 1, "信息不全待补充": 2}
    rows.sort(key=lambda item: (order.get(item["grade"], 9), -(item["years"] or 0)))
    print(
        json.dumps(
            {
                "jd_years": jd_years,
                "required_skills": must,
                "decision": "只推荐，淘汰等人确认",
                "candidates": rows,
            },
            ensure_ascii=False,
            indent=2,
        )
    )


if __name__ == "__main__":
    main()
