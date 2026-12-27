#!/usr/bin/env python3
"""Read resume text from markdown, text, Word, or PDF."""

from __future__ import annotations

import re
import sys
import zipfile
from pathlib import Path
from xml.etree import ElementTree

HERE = Path(__file__).resolve().parent
VENDOR = HERE / "vendor"
if VENDOR.is_dir() and str(VENDOR) not in sys.path:
    sys.path.insert(0, str(VENDOR))

RESUME_SUFFIXES = {".md", ".txt", ".docx", ".pdf", ".doc"}
WORD_NS = {"w": "http://schemas.openxmlformats.org/wordprocessingml/2006/main"}


def is_resume(path: Path) -> bool:
    return path.is_file() and path.suffix.lower() in RESUME_SUFFIXES


def read_resume(path: Path) -> tuple[str, str | None]:
    suffix = path.suffix.lower()
    try:
        if suffix in {".md", ".txt"}:
            return path.read_text(encoding="utf-8"), None
        if suffix == ".docx":
            return _docx_text(path), None
        if suffix == ".doc":
            return _doc_text(path), None
        if suffix == ".pdf":
            text = _pdf_text(path)
            if text.strip():
                return text, None
            return "", "这份 PDF 读不出文字，请另存为 Word 或文本"
    except Exception:
        return "", "这份简历读不出文字，请另存为 Word 或文本"
    return "", "暂不支持这种简历格式"


def _docx_text(path: Path) -> str:
    with zipfile.ZipFile(path) as archive:
        xml = archive.read("word/document.xml")
    root = ElementTree.fromstring(xml)
    lines = []
    for para in root.findall(".//w:p", WORD_NS):
        bits = [node.text or "" for node in para.findall(".//w:t", WORD_NS)]
        line = "".join(bits).strip()
        if line:
            lines.append(line)
    return "\n".join(lines)


def _doc_text(path: Path) -> str:
    textutil = Path("/usr/bin/textutil")
    if textutil.is_file():
        import subprocess

        result = subprocess.run(
            [str(textutil), "-convert", "txt", "-stdout", str(path)],
            check=False,
            capture_output=True,
            text=True,
        )
        if result.returncode == 0 and result.stdout.strip():
            return result.stdout
    raise RuntimeError("doc")


def _pdf_text(path: Path) -> str:
    try:
        from pypdf import PdfReader

        reader = PdfReader(str(path))
        pages = [(page.extract_text() or "") for page in reader.pages]
        text = "\n".join(pages).strip()
        if text:
            return text
    except Exception:
        pass
    return _pdf_text_macos(path)


def _pdf_text_macos(path: Path) -> str:
    swift = Path("/usr/bin/swift")
    if not swift.is_file():
        return ""
    import subprocess

    script = (
        "import PDFKit\n"
        "let url = URL(fileURLWithPath: CommandLine.arguments[1])\n"
        "if let doc = PDFDocument(url: url) { print(doc.string ?? \"\") }\n"
    )
    result = subprocess.run(
        [str(swift), "-e", script, str(path)],
        check=False,
        capture_output=True,
        text=True,
    )
    return result.stdout if result.returncode == 0 else ""


def name_of(path: Path, text: str) -> str:
    for line in text.splitlines():
        clean = re.sub(r"^#+\s*", "", line).strip()
        if clean:
            return clean[:20]
    return path.stem
