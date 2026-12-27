#!/usr/bin/env python3
"""Check a JD draft for missing sections and blocked wording."""

from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

REQUIRED = ["岗位职责", "任职要求", "能力素质"]
BLOCKED = [
    "仅限男性",
    "仅限女性",
    "男士优先",
    "女士优先",
    "已婚已育",
    "未婚",
    "怀孕",
    "生育计划",
    "35岁以下",
    "年龄不超过",
    "本地户籍",
    "保证年薪",
    "承诺录用",
]


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--jd", required=True)
    args = parser.parse_args()
    text = Path(args.jd).read_text(encoding="utf-8")
    missing = [name for name in REQUIRED if name not in text]
    hits = [phrase for phrase in BLOCKED if phrase in text]
    salary = bool(re.search(r"(年薪|月薪|万元).{0,8}(保证|承诺|一定)", text))
    ok = not missing and not hits and not salary
    print(
        json.dumps(
            {
                "ok": ok,
                "missing_sections": missing,
                "blocked_phrases": hits,
                "salary_promise": salary,
                "next": "待审核。通过前不发布。" if ok else "先改待审稿，再送审。",
            },
            ensure_ascii=False,
            indent=2,
        )
    )


if __name__ == "__main__":
    main()
