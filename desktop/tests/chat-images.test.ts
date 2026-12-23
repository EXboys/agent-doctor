import assert from "node:assert/strict";

await import("./vite-shims.mjs");
const { chatImageAllowed, looksLikeRasterImage, looksLikeRemoteImage } = await import("../src/chat/chat-images.ts");
const { renderMarkdown } = await import("../src/markdown.ts");

assert.equal(looksLikeRemoteImage("https://example.com/a.png"), true);
assert.equal(looksLikeRasterImage("qr.png"), true);
assert.equal(looksLikeRasterImage("icon.svg"), false);
assert.equal(chatImageAllowed("out/qr.png"), true);
assert.equal(chatImageAllowed("https://example.com/a.png"), false);
assert.equal(chatImageAllowed("icon.svg"), false);

const html = renderMarkdown("见图 ![码](out/qr.png) 和 ![远](https://example.com/a.png)");
assert.match(html, /data-chat-image="out\/qr.png"/);
assert.match(html, /chat-reply-image/);
assert.doesNotMatch(html, /src="https:\/\/example.com\/a.png"/);
console.log("chat images ok");
