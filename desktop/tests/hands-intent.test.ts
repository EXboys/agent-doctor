/**
 * Run from desktop/: node --import tsx tests/hands-intent.test.ts
 */

function assert(cond: boolean, msg: string) {
  if (!cond) throw new Error(msg);
}

globalThis.localStorage = {
  getItem: () => "zh",
  setItem: () => undefined,
  removeItem: () => undefined,
  clear: () => undefined,
  key: () => null,
  length: 0,
};

const { handsBlockForText } = await import("../src/chat/hands-intent.ts");

assert(handsBlockForText("帮我打开浏览器看看订单", false, false) === null, "browser switch off still sends");
assert(handsBlockForText("帮我打开浏览器看看订单", true, false) === null, "browser switch on still sends");
assert(handsBlockForText("去千牛里回这句", false, false) === null, "computer switch off still sends");
assert(handsBlockForText("去千牛里回这句", false, true) === null, "computer switch on still sends");
assert(
  handsBlockForText("打开浏览器，再去千牛发货", false, false) === null,
  "closed switches do not keyword-block send",
);
assert(handsBlockForText("这件什么时候发货", false, false) === null, "plain chat is free");
assert(handsBlockForText("你好", false, false) === null, "plain chat is not blocked");
assert(handsBlockForText("操作一下电脑试下", false, false) === null, "computer ask is not keyword-blocked");
console.log("hands-intent ok");
