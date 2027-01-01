import assert from "node:assert/strict";
import {
  pathsFromPasteText,
  pathsFromUriList,
  planClipboardPaste,
  textMatchesFileNames,
} from "../src/chat/clipboard-paste.ts";

assert.deepEqual(pathsFromPasteText("/tmp/paste-file-test.txt"), [
  "/tmp/paste-file-test.txt",
]);
assert.deepEqual(pathsFromPasteText("file:///tmp/note.txt"), ["/tmp/note.txt"]);
assert.deepEqual(pathsFromPasteText("C:\\Users\\me\\note.txt"), [
  "C:\\Users\\me\\note.txt",
]);
assert.deepEqual(pathsFromPasteText("请看这个文件"), []);
assert.deepEqual(pathsFromPasteText("/tmp/a.txt\n不是路径"), []);
assert.deepEqual(pathsFromUriList("# comment\nfile:///tmp/a.txt\n"), ["/tmp/a.txt"]);

assert.equal(
  planClipboardPaste({
    text: "/tmp/paste-file-test.txt",
    hasImage: false,
  }).kind,
  "files",
);
assert.equal(
  planClipboardPaste({
    text: "WECHAT-LIKE-TEXT",
    hasImage: true,
  }).kind,
  "text",
);
assert.equal(
  planClipboardPaste({
    text: "",
    hasImage: true,
  }).kind,
  "images",
);
assert.equal(
  planClipboardPaste({
    text: "hello",
    hasImage: false,
  }).kind,
  "text",
);
assert.equal(
  planClipboardPaste({
    text: "",
    hasFilesType: true,
    hasImage: true,
  }).kind,
  "files",
);

// Windows Explorer "Copy as path" double quotes & macOS single-quoted paths
assert.deepEqual(pathsFromPasteText('"C:\\Users\\me\\My Docs\\report.xlsx"'), [
  "C:\\Users\\me\\My Docs\\report.xlsx",
]);
assert.deepEqual(pathsFromPasteText("'/Users/me/Desktop/my file.pdf'"), [
  "/Users/me/Desktop/my file.pdf",
]);
assert.equal(
  planClipboardPaste({
    text: '"C:\\Users\\me\\report.xlsx"',
    hasImage: false,
  }).kind,
  "files",
);

// Bare filename fallback detection for Finder/Explorer copy when WebView omits "Files"
assert.equal(textMatchesFileNames("report.pdf", ["/Users/me/Desktop/report.pdf"]), true);
assert.equal(textMatchesFileNames("a.txt\nb.txt", ["/tmp/a.txt", "/tmp/b.txt"]), true);
assert.equal(textMatchesFileNames("帮我看一下 report.pdf", ["/Users/me/Desktop/report.pdf"]), false);

console.log("clipboard paste ok");
