import assert from "node:assert/strict";

await import("./vite-shims.mjs");
const { chatImageAllowed, looksLikeVideo, normalizeMediaQuery } = await import("../src/chat/chat-images.ts");
const { renderMarkdown } = await import("../src/markdown.ts");

assert.equal(looksLikeVideo("/tmp/clip.mp4"), true);
assert.equal(looksLikeVideo("clip.MOV"), true);
assert.equal(looksLikeVideo("pic.png"), false);
assert.equal(chatImageAllowed("out/clip.webm"), true);
assert.equal(chatImageAllowed("https://example.com/clip.mp4"), false);
assert.equal(chatImageAllowed("<file:///Users/a/My Clip.mp4>"), true);
assert.equal(normalizeMediaQuery("<file:///Users/a/My%20Clip.mp4>"), "/Users/a/My Clip.mp4");
assert.equal(normalizeMediaQuery("file:///C:/v/clip.mp4"), "C:/v/clip.mp4");

const embedded = renderMarkdown("做好了 ![视频](/Users/a/Library/Application Support/x.mp4)".replace("Application Support/x", "gx"));
assert.match(embedded, /data-chat-image="\/Users\/a\/Library\/gx\.mp4"/);

const angled = renderMarkdown("![视频](</Users/a/My Clip.mp4>)");
assert.match(angled, /data-chat-image="&lt;\/Users\/a\/My Clip\.mp4&gt;"/);

const link = renderMarkdown("看这里 [成片](out/demo.mp4)");
assert.match(link, /data-chat-image="out\/demo\.mp4"/);
assert.doesNotMatch(link, /<a /);

const remote = renderMarkdown("[成片](https://example.com/demo.mp4)");
assert.match(remote, /<a href="https:\/\/example\.com\/demo\.mp4"/);
assert.doesNotMatch(remote, /data-chat-image/);

const image = renderMarkdown("![图](out/qr.png)");
assert.match(image, /chat-reply-image/);
console.log("chat media ok");
