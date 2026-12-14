// Drives the TomaCraft relay in tomacord/runtime.js against the mock discord.js. Run: node bridge.test.js
"use strict";
const assert = require("assert");
const fs = require("fs");
const os = require("os");
const path = require("path");
const Module = require("module");

process.env.NODE_PATH = path.join(__dirname, "mock");
Module._initPaths();
const mock = require("discord.js");

const bot = fs.mkdtempSync(path.join(os.tmpdir(), "tomacord-bridge-"));
const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tomacraft-bridge-"));
fs.writeFileSync(path.join(bot, "tomacord.json"), JSON.stringify({ name: "Relay", commands: [], functions: [] }));
const channel = "123456789012345678";
process.env.TOMACRAFT_BRIDGES = JSON.stringify([{ server: "den", name: "Den", channel, chat: true, events: true, dir }]);
const out = path.join(dir, "den.out.jsonl");
fs.writeFileSync(out, JSON.stringify({ kind: "join", player: "Old" }) + "\n"); // from before the bot started: skipped

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

(async () => {
  process.argv[2] = bot;
  process.env.TOMACORD_TOKEN = "x".repeat(60);
  const origLog = console.log;
  const logs = [];
  console.log = (...a) => logs.push(a.join(" "));
  require("../runtime.js");
  await sleep(50);
  const client = global.__client;

  assert(client.options.intents.includes(mock.GatewayIntentBits.MessageContent), "chat needs message content");
  assert.deepStrictEqual(client.registered.map((c) => c.name), ["minecraft"]);
  assert(!fs.existsSync(out), "old events are dropped");

  const ev = (e) => fs.appendFileSync(out, JSON.stringify(e) + "\n");
  ev({ kind: "start" });
  ev({ kind: "join", player: "Steve" });
  ev({ kind: "chat", player: "Steve", text: "hi *there* @everyone" });
  await sleep(1800);
  const sent = mock.__sent.filter((m) => m.to === `channel:${channel}`);
  assert.strictEqual(sent.length, 1, "batched into one message");
  assert.strictEqual(sent[0].content, "🟢 **Den** is online\n📥 **Steve** joined Den\n**Steve**: hi \\*there\\* @​everyone");
  assert.deepStrictEqual(sent[0].allowedMentions, { parse: [] });

  client.emit("messageCreate", { author: { username: "ann", bot: false }, member: { displayName: "Ann" }, channelId: channel, cleanContent: "hello\nminecraft", attachments: new Map() });
  client.emit("messageCreate", { author: { username: "x", bot: true }, channelId: channel, cleanContent: "bot talk" });
  client.emit("messageCreate", { author: { username: "y", bot: false }, channelId: "999", cleanContent: "other channel" });
  const inbox = fs.readFileSync(path.join(dir, "den.in.jsonl"), "utf8").trim().split("\n").map((l) => JSON.parse(l));
  assert.deepStrictEqual(inbox, [{ author: "Ann", text: "hello minecraft" }]);

  fs.writeFileSync(path.join(dir, "den.status.json"), JSON.stringify({ name: "Den", state: "running", players: ["Steve"], max: 20, version: "1.21.1", loader: "Paper" }));
  let reply;
  client.emit("interactionCreate", { commandName: "minecraft", isChatInputCommand: () => true, reply: async (p) => (reply = p) });
  await sleep(30);
  assert.strictEqual(reply.embeds[0].title, "Den");
  assert.match(reply.embeds[0].description, /Online · 1\/20 players/);
  assert.strictEqual(reply.embeds[0].fields[0].value, "Steve");

  console.log = origLog;
  assert(logs.some((l) => l.includes("TomaCraft: relaying Den")));
  console.log("bridge: all checks passed");
  process.exit(0);
})().catch((e) => { console.error(e); process.exit(1); });
