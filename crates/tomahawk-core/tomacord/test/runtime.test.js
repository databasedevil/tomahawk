// Drives tomacord/runtime.js against a mock discord.js. Run: node runtime.test.js
"use strict";
const assert = require("assert");
const fs = require("fs");
const os = require("os");
const path = require("path");
const Module = require("module");

process.env.NODE_PATH = path.join(__dirname, "mock");
Module._initPaths();
const mock = require("discord.js");

const bot = fs.mkdtempSync(path.join(os.tmpdir(), "tomacord-"));
fs.mkdirSync(path.join(bot, "commands"));
fs.writeFileSync(path.join(bot, "commands", "count.js"),
  "module.exports = async (i, ctx) => { const n = (ctx.store.get('n') || 0) + 1; ctx.store.set('n', n); await i.reply(`count ${n}`); };");
fs.writeFileSync(path.join(bot, "tomacord.json"), JSON.stringify({
  name: "Test", presence: { status: "idle", activity_type: "Watching", activity_text: "the tests" },
  commands: [
    { name: "hello", description: "hi", options: [{ name: "who", kind: "user", required: false }],
      actions: [{ type: "reply", content: "Hello {option.who} from {user.name} in {server}" }] },
    { name: "secret", description: "s", actions: [{ type: "reply", content: "shh", ephemeral: true }, { type: "add_role", role_id: "555555555555555555" }] },
    { name: "count", description: "c", mode: "code" },
    { name: "off", description: "disabled", enabled: false, actions: [] },
  ],
  functions: [
    { name: "greet", event: "message", contains: "hello", actions: [{ type: "react", emoji: "👋" }, { type: "reply", content: "hi {user}" }] },
    { name: "welcome", event: "member_join", actions: [{ type: "send", content: "Welcome {user} to {server}!" }] },
  ],
}));

const replies = [];
const roles = [];
const user = (id, name) => ({ id, username: name, globalName: name, bot: false, displayAvatarURL: () => "a.png", send: async () => {} });
const guild = { name: "Test Server", memberCount: 3, systemChannel: { id: "9", send: async (p) => replies.push({ to: "system", ...p }) } };
const member = (u) => ({ user: u, guild, displayName: u.username, roles: { add: async (r) => roles.push(["add", u.id, r]), remove: async () => {} } });
function interaction(name, optionsData = []) {
  const u = user("100", "alice");
  return {
    commandName: name, user: u, member: member(u), guild, channel: { id: "7", name: "general" },
    replied: false, deferred: false, isChatInputCommand: () => true,
    options: { data: optionsData, getUser: (n) => (optionsData.find((o) => o.name === n) || {}).user, getMember: (n) => (optionsData.find((o) => o.name === n) || {}).member },
    async reply(p) { this.replied = true; if (typeof p === "string") p = { content: p }; replies.push({ to: name, ...p }); },
    async followUp(p) { replies.push({ to: name + ":followUp", ...p }); },
  };
}
const tick = () => new Promise((r) => setTimeout(r, 30));

(async () => {
  process.argv[2] = bot;
  process.env.TOMACORD_TOKEN = "x".repeat(60);
  const logs = [];
  const origLog = console.log;
  console.log = (...a) => { logs.push(a.join(" ")); };
  require("../runtime.js");
  await tick();
  const client = global.__client;

  // Intents follow the functions used.
  assert(client.options.intents.includes(mock.GatewayIntentBits.MessageContent));
  assert(client.options.intents.includes(mock.GatewayIntentBits.GuildMembers));
  // Registered commands: enabled ones only, with option types mapped.
  assert.deepStrictEqual(client.registered.map((c) => c.name), ["hello", "secret", "count"]);
  assert.strictEqual(client.registered[0].options[0].type, mock.ApplicationCommandOptionType.User);
  assert.deepStrictEqual(client.presence, { status: "idle", activities: [{ name: "the tests", type: 3 }] });
  assert(logs.some((l) => l.includes("TOMACORD_STATUS connected TestBot#0001")));

  const bob = user("200", "bob");
  client.emit("interactionCreate", interaction("hello", [{ name: "who", user: bob, member: member(bob) }]));
  await tick();
  assert.strictEqual(replies.pop().content, "Hello <@200> from alice in Test Server");

  client.emit("interactionCreate", interaction("secret"));
  await tick();
  const r = replies.pop();
  assert.strictEqual(r.flags, 64);
  assert.deepStrictEqual(roles.pop(), ["add", "100", "555555555555555555"]);

  client.emit("interactionCreate", interaction("count"));
  client.emit("interactionCreate", interaction("count"));
  await tick();
  assert.deepStrictEqual(replies.splice(-2).map((x) => x.content), ["count 1", "count 2"]);

  const reacts = [];
  const msg = (text, author) => ({ content: text, author, member: null, guild, channel: { id: "7" },
    react: async (e) => reacts.push(e), reply: async (p) => replies.push({ to: "msg", ...p }) });
  client.emit("messageCreate", msg("well HELLO there", bob));
  client.emit("messageCreate", msg("nothing", bob));
  client.emit("messageCreate", msg("hello from a bot", { ...bob, bot: true }));
  await tick();
  assert.deepStrictEqual(reacts, ["👋"]);
  assert.strictEqual(replies.pop().content, "hi <@200>");

  client.emit("guildMemberAdd", member(bob));
  await tick();
  assert.deepStrictEqual(replies.pop(), { to: "system", content: "Welcome <@200> to Test Server!", allowedMentions: { parse: ["users", "roles"] } });

  console.log = origLog;
  await new Promise((r) => setTimeout(r, 300));
  assert.strictEqual(JSON.parse(fs.readFileSync(path.join(bot, "data.json"), "utf8")).n, 2, "store persists");
  console.log("runtime.js: all checks passed");
  process.exit(0);
})().catch((e) => { console.error(e); process.exit(1); });
