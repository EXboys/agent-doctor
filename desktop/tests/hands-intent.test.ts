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

const { handsBlockForText, promptRequestsComputerUse } = await import("../src/chat/hands-intent.ts");

assert(handsBlockForText("帮我打开浏览器看看订单", false, false) === "browser", "browser stays off");
assert(handsBlockForText("帮我打开浏览器看看订单", true, false) === null, "browser switch allows it");
assert(promptRequestsComputerUse("去千牛里回这句"), "qianniu needs the computer");
assert(!promptRequestsComputerUse("千牛是什么"), "naming qianniu is not a request");
assert(!promptRequestsComputerUse("看看这个项目"), "looking at this project is not computer use");
assert(!promptRequestsComputerUse("继续"), "a bare continue is not computer use");
assert(!promptRequestsComputerUse("确认"), "a bare confirm is not computer use");
assert(promptRequestsComputerUse("给张三发微信：在干嘛"), "send a chat message");
assert(promptRequestsComputerUse("给张三发短信：到了吗"), "send an SMS");
assert(promptRequestsComputerUse("给李四发QQ：在吗"), "send a QQ message");
assert(promptRequestsComputerUse("在飞书里给张三发一条消息"), "send a Feishu message");
assert(promptRequestsComputerUse("把这份表格发给微信里的张三"), "send an existing file via app");
assert(promptRequestsComputerUse("打开备忘录"), "open an app");
assert(promptRequestsComputerUse("打开企业微信"), "open WeCom by its full name");
assert(promptRequestsComputerUse("切到钉钉"), "switch to an app");
assert(promptRequestsComputerUse("点一下发送"), "click the front window");
assert(promptRequestsComputerUse("在微信里点击发送"), "click inside a named app");
assert(!promptRequestsComputerUse("给登录按钮加上点击事件"), "coding click is not computer use");
assert(!promptRequestsComputerUse("点击事件怎么写"), "a click-handler question is not computer use");
assert(promptRequestsComputerUse("看看微信里刚才那句"), "look at an app");
assert(!promptRequestsComputerUse("微信打不开"), "a problem report is not a request");
assert(!promptRequestsComputerUse("微信怎么打开"), "a how-to question is not a request");
assert(!promptRequestsComputerUse("微信发票怎么开"), "invoice question is not a request");
assert(!promptRequestsComputerUse("做一张海报"), "a poster is a file");
assert(!promptRequestsComputerUse("打开微信做一张海报"), "a poster stays a file");
assert(!promptRequestsComputerUse("画一个直径 50 的圆"), "a sized circle is a file");
assert(!promptRequestsComputerUse("做一个表格"), "a spreadsheet is a file");
assert(!promptRequestsComputerUse("这个报错和微信无关"), "naming an app is not a request");
assert(!promptRequestsComputerUse("在网页上点一下登录"), "a web click stays in the browser");
assert(handsBlockForText("去千牛里回这句", false, false) === "computer", "computer stays off");
assert(handsBlockForText("去千牛里回这句", false, true) === null, "computer switch allows it");
assert(
  handsBlockForText("打开浏览器，再去千牛发货", false, false) === "both",
  "both switches",
);
assert(handsBlockForText("这件什么时候发货", false, false) === null, "plain chat is free");
assert(!promptRequestsComputerUse("分析一下这个"), "analyzing an attached picture is not computer use");
assert(!promptRequestsComputerUse("你好"), "plain chat is not computer use");
assert(promptRequestsComputerUse("操作一下电脑试下"), "asking to try the computer");
assert(promptRequestsComputerUse("操作这台电脑"), "asking to operate this computer");
console.log("hands-intent ok");
