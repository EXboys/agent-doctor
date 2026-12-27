import assert from "node:assert/strict";
import {
  pathsFromPasteText,
  pathsFromUriList,
  planClipboardPaste,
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

console.log("clipboard paste ok");
