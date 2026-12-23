/**
 * Run from desktop/: node --import tsx tests/file-links.test.ts
 */
import assert from "node:assert/strict";
import { FILE_LINK_MISS_MS, fileLinkMissExpired } from "../src/chat/file-links.ts";

assert.equal(fileLinkMissExpired(1_000, 1_000 + FILE_LINK_MISS_MS - 1), false);
assert.equal(fileLinkMissExpired(1_000, 1_000 + FILE_LINK_MISS_MS), true);
console.log("file links ok");
