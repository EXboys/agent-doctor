#!/usr/bin/env python3
"""Match a job request against markdown JD files. Prints JSON."""

from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

TOKEN = re.compile(r"[\u4e00-\u9fff]{2,}|[A-Za-z][A-Za-z0-9.+#-]{1,}")
STOP = {
    "岗位",
    "要求",
    "负责",
    "工作",
    "我们",
    "以及",
    "或者",
    "进行",
    "相关",
    "能力",
    "经验",
    "以上",
    "优先",
    "招聘",
    "需求",
    "职责",
    "任职",
}
DIRECTION = {
    "java": {"java", "后端", "spring", "boot"},
    "frontend": {"前端", "javascript", "vue", "react", "css"},
    "product": {"产品", "经理", "需求", "原型"},
    "hr": {"hrbp", "人力", "招聘", "绩效"},
    "sales": {"销售", "客户", "商务"},
}


def tokens(text: str) -> set[str]:
    return {t.lower() for t in TOKEN.findall(text) if t.lower() not in STOP}


def title_of(text: str, fallback: str) -> str:
    for line in text.splitlines():
        line = line.strip()
        if line.startswith("#"):
            return line.lstrip("#").strip()
    return fallback


def field(text: str, label: str) -> str:
    match = re.search(rf"{label}[:：]\s*(.+)", text)
    return match.group(1).strip() if match else ""


def direction_of(text: str) -> str | None:
    bag = tokens(text)
    best = None
    best_hits = 0
    for name, keys in DIRECTION.items():
        hits = len(bag & keys)
        if hits > best_hits:
            best = name
            best_hits = hits
    return best if best_hits else None


def score(query: set[str], doc: set[str], query_title: set[str], doc_title: set[str]) -> float:
    if not query or not doc:
        return 0.0
    base = len(query & doc) / len(query)
    title_bonus = 0.15 if query_title and query_title & doc_title else 0.0
    return min(1.0, base + title_bonus)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--request", required=True)
    parser.add_argument("--library", required=True)
    parser.add_argument("--threshold", type=float, default=0.35)
    args = parser.parse_args()

    request_text = Path(args.request).read_text(encoding="utf-8")
    query = tokens(request_text)
    query_title = tokens(field(request_text, "岗位名称") or title_of(request_text, ""))
    query_dir = direction_of(request_text)
    library = Path(args.library)

    hits = []
    if library.is_dir():
        for path in sorted(library.glob("*.md")):
            text = path.read_text(encoding="utf-8")
            doc = tokens(text)
            title = title_of(text, path.stem)
            doc_dir = direction_of(title + "\n" + text)
            same_dir = query_dir is None or doc_dir is None or query_dir == doc_dir
            value = score(query, doc, query_title, tokens(title))
            if not same_dir:
                value = round(value * 0.4, 3)
            hits.append(
                {
                    "file": str(path),
                    "title": title,
                    "score": round(value, 3),
                    "direction": doc_dir,
                    "same_direction": same_dir,
                    "overlap": sorted(query & doc)[:12],
                    "gaps": sorted(query - doc)[:12],
                }
            )
    hits.sort(key=lambda item: item["score"], reverse=True)
    best = hits[0] if hits else None
    matched = bool(
        best
        and best["score"] >= args.threshold
        and best.get("same_direction", True)
    )
    print(
        json.dumps(
            {
                "matched": matched,
                "threshold": args.threshold,
                "request_direction": query_dir,
                "best": best,
                "hits": hits[:5],
            },
            ensure_ascii=False,
            indent=2,
        )
    )


if __name__ == "__main__":
    main()
