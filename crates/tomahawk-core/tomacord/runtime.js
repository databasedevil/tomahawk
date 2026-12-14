// TomaCord runtime: runs a bot described by tomacord.json with discord.js 14.
// Started by Tomahawk as: node runtime.js <bot folder>   (token in TOMACORD_TOKEN)
//
// Status lines for Tomahawk: "TOMACORD_STATUS <starting|connected|error> <detail>".
// Exit code 78 means a configuration problem a restart won't fix.
"use strict";

const fs = require("fs");
const path = require("path");
const discord = require("discord.js");
const { Client, GatewayIntentBits: I, Partials, Events, ActivityType, ApplicationCommandOptionType: T } = discord;

const botDir = path.resolve(process.argv[2] || ".");
const manifest = JSON.parse(fs.readFileSync(path.join(botDir, "tomacord.json"), "utf8"));
const token = process.env.TOMACORD_TOKEN || process.env.DISCORD_TOKEN;

const stamp = () => new Date().toISOString().replace("T", " ").slice(0, 19);
const log = (...a) => console.log(stamp(), ...a);
const status = (state, detail = "") => console.log(`${stamp()} TOMACORD_STATUS ${state} ${detail}`.trim());
const fail = (msg, code = 78) => {
  status("error", msg);
  process.exit(code);
};

if (!token) fail("No token set. Add the bot token in Tomahawk.");

// ---------------------------------------------------------------- store
// Small key/value store kept in data.json, for code that needs to remember things.
const storeFile = path.join(botDir, "data.json");
let storeData = {};
try { storeData = JSON.parse(fs.readFileSync(storeFile, "utf8")); } catch {}
let storeTimer = null;
const store = {
  get: (k) => storeData[k],
  set: (k, v) => {
    storeData[k] = v;
    clearTimeout(storeTimer);
    storeTimer = setTimeout(() => fs.writeFile(storeFile, JSON.stringify(storeData, null, 2), () => {}), 250);
    return v;
  },
  delete: (k) => store.set(k, undefined),
  all: () => ({ ...storeData }),
};

// ---------------------------------------------------------------- intents
const commands = (manifest.commands || []).filter((c) => c.enabled !== false);
const functions = (manifest.functions || []).filter((f) => f.enabled !== false);
const intents = new Set([I.Guilds]);
for (const f of functions) {
  if (f.event === "message") [I.GuildMessages, I.MessageContent, I.DirectMessages].forEach((x) => intents.add(x));
  if (f.event === "member_join" || f.event === "member_leave") intents.add(I.GuildMembers);
  if (f.event === "reaction_add") [I.GuildMessages, I.GuildMessageReactions].forEach((x) => intents.add(x));
}
// TomaCraft: Minecraft servers this bot relays (set by Tomahawk).
const bridges = (() => {
  try { return JSON.parse(process.env.TOMACRAFT_BRIDGES || "[]").filter((b) => b && b.server && b.channel && b.dir); }
  catch { return []; }
})();
if (bridges.some((b) => b.chat)) [I.GuildMessages, I.MessageContent].forEach((x) => intents.add(x));

const client = new Client({
  intents: [...intents],
  partials: [Partials.Message, Partials.Channel, Partials.Reaction, Partials.GuildMember, Partials.User],
});

// ---------------------------------------------------------------- templates
function render(text, vars) {
  return String(text || "").replace(/\{([a-z0-9_.-]+)\}/gi, (m, key) => {
    const v = vars[key.toLowerCase()];
    return v === undefined || v === null ? m : String(v);
  });
}

function mention(value) {
  if (!value) return "";
  if (value.user && value.guild) return `<@${value.user.id}>`; // member
  if (value.username !== undefined) return `<@${value.id}>`; // user
  if (value.hexColor !== undefined) return `<@&${value.id}>`; // role
  if (value.type !== undefined && value.id) return `<#${value.id}>`; // channel
  return String(value);
}

function varsFor({ user, member, guild, channel, interaction, message }) {
  const now = new Date();
  const v = {
    user: user ? `<@${user.id}>` : "",
    "user.name": user ? user.globalName || user.username : "",
    "user.username": user ? user.username : "",
    "user.id": user ? user.id : "",
    "user.avatar": user ? user.displayAvatarURL() : "",
    server: guild ? guild.name : "",
    "server.members": guild ? guild.memberCount : "",
    channel: channel ? `<#${channel.id}>` : "",
    "channel.name": channel && channel.name ? channel.name : "",
    message: message ? message.content : "",
    date: now.toLocaleDateString(),
    time: now.toLocaleTimeString(),
    bot: client.user ? client.user.username : "",
  };
  if (member && member.displayName) v["user.nick"] = member.displayName;
  if (interaction) {
    for (const o of interaction.options.data || []) {
      const val = o.member || o.user || o.role || o.channel || o.value;
      v[`option.${o.name}`] = typeof val === "object" ? mention(val) : val;
    }
  }
  return v;
}

function embedFrom(e, vars) {
  if (!e || !(e.title || e.description || e.image_url)) return null;
  const out = {};
  if (e.title) out.title = render(e.title, vars).slice(0, 256);
  if (e.description) out.description = render(e.description, vars).slice(0, 4096);
  if (e.color) out.color = parseInt(String(e.color).replace("#", ""), 16) || undefined;
  if (e.footer) out.footer = { text: render(e.footer, vars).slice(0, 2048) };
  if (e.image_url) out.image = { url: render(e.image_url, vars) };
  return out;
}

function payload(a, vars, ephemeral) {
  const p = {};
  const content = render(a.content, vars);
  if (content) p.content = content.slice(0, 2000);
  const embed = embedFrom(a.embed, vars);
  if (embed) p.embeds = [embed];
  if (!p.content && !p.embeds) p.content = "​";
  if (ephemeral) p.flags = discord.MessageFlags ? discord.MessageFlags.Ephemeral : 64;
  p.allowedMentions = { parse: ["users", "roles"] };
  return p;
}

// ---------------------------------------------------------------- simple actions
async function runActions(actions, c) {
  const vars = varsFor(c);
  let replied = false;
  for (const a of actions || []) {
    switch (a.type) {
      case "reply": {
        const p = payload(a, vars, a.ephemeral);
        if (c.interaction) {
          if (c.interaction.replied || c.interaction.deferred) await c.interaction.followUp(p);
          else await c.interaction.reply(p);
          replied = true;
        } else if (c.message) await c.message.reply(p);
        else if (c.channel && c.channel.send) await c.channel.send(p);
        break;
      }
      case "send": {
        const id = a.channel_id || c.defaultChannelId;
        let ch = id ? await client.channels.fetch(id) : c.channel || (c.guild && c.guild.systemChannel);
        if (!ch || !ch.send) throw new Error("send: no channel to send to (set a channel ID)");
        await ch.send(payload(a, vars, false));
        break;
      }
      case "dm": {
        const target = targetUser(a, c);
        if (!target) throw new Error("dm: no user to message");
        await target.send(payload(a, vars, false));
        break;
      }
      case "add_role":
      case "remove_role": {
        const member = await targetMember(a, c);
        if (!member) throw new Error(`${a.type}: this only works inside a server`);
        if (a.type === "add_role") await member.roles.add(a.role_id);
        else await member.roles.remove(a.role_id);
        break;
      }
      case "react": {
        if (c.message) await c.message.react(a.emoji);
        break;
      }
      default:
        log(`Unknown action type "${a.type}"`);
    }
  }
  // Slash commands must always be answered.
  if (c.interaction && !replied && !c.interaction.replied && !c.interaction.deferred) {
    await c.interaction.reply(payload({ content: "Done ✅" }, vars, true));
  }
}

function targetUser(a, c) {
  if (a.target && c.interaction) return c.interaction.options.getUser(a.target);
  return c.user;
}
async function targetMember(a, c) {
  if (a.target && c.interaction) return c.interaction.options.getMember(a.target);
  if (c.member && c.member.roles) return c.member;
  if (c.guild && c.user) return c.guild.members.fetch(c.user.id);
  return null;
}

// ---------------------------------------------------------------- code
function loadCode(group, name) {
  const file = path.join(botDir, group, `${name}.js`);
  const mod = require(file);
  const fn = typeof mod === "function" ? mod : mod.run || mod.default;
  if (typeof fn !== "function") throw new Error(`${group}/${name}.js must export a function`);
  return fn;
}
const ctx = { client, discord, store, render, log, botDir };

// ---------------------------------------------------------------- commands
const optionType = { string: T.String, integer: T.Integer, number: T.Number, boolean: T.Boolean, user: T.User, role: T.Role, channel: T.Channel };
const handlers = new Map();
const definitions = [];
for (const c of commands) {
  try {
    handlers.set(c.name, c.mode === "code" ? { code: loadCode("commands", c.name) } : { actions: c.actions });
    definitions.push({
      name: c.name,
      description: c.description || c.name,
      options: (c.options || []).map((o) => ({
        name: o.name,
        description: o.description || o.name,
        type: optionType[o.kind] || T.String,
        required: !!o.required,
      })),
    });
  } catch (e) {
    log(`Command /${c.name} was skipped: ${e.message}`);
  }
}

client.on(Events.InteractionCreate, async (interaction) => {
  if (!interaction.isChatInputCommand()) return;
  const h = handlers.get(interaction.commandName);
  if (!h) return;
  try {
    if (h.code) await h.code(interaction, ctx);
    else
      await runActions(h.actions, {
        interaction,
        user: interaction.user,
        member: interaction.member,
        guild: interaction.guild,
        channel: interaction.channel,
      });
  } catch (e) {
    log(`/${interaction.commandName} failed:`, e && e.stack ? e.stack : e);
    const msg = { content: `⚠️ Something went wrong: ${e.message || e}`.slice(0, 1900), flags: 64 };
    try {
      if (interaction.replied || interaction.deferred) await interaction.followUp(msg);
      else await interaction.reply(msg);
    } catch {}
  }
});

// ---------------------------------------------------------------- functions
async function runFunction(f, args, c) {
  try {
    if (f.mode === "code") await loadCode("functions", f.name)(...args, ctx);
    else await runActions(f.actions, { ...c, defaultChannelId: f.channel_id });
  } catch (e) {
    log(`Function ${f.name} failed:`, e && e.stack ? e.stack : e);
  }
}

for (const f of functions) {
  switch (f.event) {
    case "message":
      client.on(Events.MessageCreate, async (message) => {
        if (message.author.bot) return;
        if (f.contains && !message.content.toLowerCase().includes(f.contains.toLowerCase())) return;
        await runFunction(f, [message], { message, user: message.author, member: message.member, guild: message.guild, channel: message.channel });
      });
      break;
    case "member_join":
    case "member_leave":
      client.on(f.event === "member_join" ? Events.GuildMemberAdd : Events.GuildMemberRemove, async (member) => {
        await runFunction(f, [member], { user: member.user, member, guild: member.guild });
      });
      break;
    case "reaction_add":
      client.on(Events.MessageReactionAdd, async (reaction, user) => {
        if (user.bot) return;
        if (reaction.partial) {
          try { await reaction.fetch(); } catch { return; }
        }
        const message = reaction.message;
        await runFunction(f, [reaction, user], { user, guild: message.guild, channel: message.channel, message });
      });
      break;
    case "ready":
      client.once(Events.ClientReady, async () => runFunction(f, [client], {}));
      break;
    case "interval":
      client.once(Events.ClientReady, () => {
        const ms = Math.max(1, Number(f.interval_minutes) || 60) * 60 * 1000;
        setInterval(() => runFunction(f, [], { defaultChannelId: f.channel_id }), ms);
      });
      break;
  }
}

// ---------------------------------------------------------------- TomaCraft bridge
// Tomahawk appends game events to <server>.out.jsonl; Discord messages go to <server>.in.jsonl.
// A queue is taken by renaming it first, so half-written lines are never read.
if (bridges.length) {
  const esc = (t) => String(t ?? "").replace(/([\\*_~`|>#\[\]()<-])/g, "\\$1").replace(/@/g, "@\u200b");
  const take = (file) => {
    const tmp = file + ".taking";
    try { fs.renameSync(file, tmp); } catch { return []; }
    let text = "";
    try { text = fs.readFileSync(tmp, "utf8"); } catch {}
    try { fs.unlinkSync(tmp); } catch {}
    return text.split("\n").filter(Boolean).map((l) => { try { return JSON.parse(l); } catch { return null; } }).filter(Boolean);
  };
  const line = (b, e) => {
    switch (e.kind) {
      case "chat": return b.chat ? `**${esc(e.player)}**: ${esc(e.text)}` : null;
      case "join": return b.events ? `📥 **${esc(e.player)}** joined ${esc(b.name)}` : null;
      case "leave": return b.events ? `📤 **${esc(e.player)}** left ${esc(b.name)}` : null;
      case "death": return b.events ? `💀 ${esc(e.text)}` : null;
      case "advancement": return b.events ? `🏆 ${esc(e.text)}` : null;
      case "start": return b.events ? `🟢 **${esc(b.name)}** is online` : null;
      case "stop": return b.events ? `🔴 **${esc(b.name)}** stopped` : null;
      case "crash": return b.events ? `⚠️ **${esc(b.name)}** stopped unexpectedly` : null;
      default: return null;
    }
  };
  const outFile = (b) => path.join(b.dir, `${b.server}.out.jsonl`);
  const relay = async () => {
    for (const b of bridges) {
      const lines = take(outFile(b)).map((e) => line(b, e)).filter(Boolean);
      if (!lines.length) continue;
      let ch;
      try { ch = await client.channels.fetch(b.channel); } catch (e) { log(`TomaCraft: can't open channel ${b.channel}: ${e.message || e}`); continue; }
      let buf = "";
      const flush = async () => { if (buf) { try { await ch.send({ content: buf, allowedMentions: { parse: [] } }); } catch (e) { log(`TomaCraft: sending to ${b.channel} failed: ${e.message || e}`); } buf = ""; } };
      for (const l of lines) {
        if (buf.length + l.length + 1 > 1900) await flush();
        buf += (buf ? "\n" : "") + l.slice(0, 1900);
      }
      await flush();
    }
  };
  client.once(Events.ClientReady, () => {
    for (const b of bridges) take(outFile(b)); // skip what happened while the bot was off
    log(`TomaCraft: relaying ${bridges.map((b) => b.name).join(", ")}`);
    let busy = false;
    setInterval(async () => { if (busy) return; busy = true; try { await relay(); } finally { busy = false; } }, 1500);
  });
  client.on(Events.MessageCreate, (message) => {
    if (!message.author || message.author.bot || message.webhookId) return;
    for (const b of bridges) {
      if (!b.chat || (message.channelId || (message.channel && message.channel.id)) !== b.channel) continue;
      let text = String(message.cleanContent ?? message.content ?? "").replace(/\s+/g, " ").trim();
      if (message.attachments && message.attachments.size) text = (text + " [attachment]").trim();
      if (!text) continue;
      const author = (message.member && message.member.displayName) || message.author.globalName || message.author.username;
      try {
        fs.appendFileSync(path.join(b.dir, `${b.server}.in.jsonl`), JSON.stringify({ author: String(author).slice(0, 32), text: text.slice(0, 240) }) + "\n");
      } catch (e) { log(`TomaCraft: couldn't pass a message on: ${e.message || e}`); }
    }
  });
  // /minecraft: who's online on each relayed server.
  if (!handlers.has("minecraft")) {
    definitions.push({ name: "minecraft", description: "Minecraft server status" });
    handlers.set("minecraft", {
      code: async (interaction) => {
        const embeds = bridges.slice(0, 10).map((b) => {
          let st = {};
          try { st = JSON.parse(fs.readFileSync(path.join(b.dir, `${b.server}.status.json`), "utf8")); } catch {}
          const online = st.state === "running";
          const players = Array.isArray(st.players) ? st.players : [];
          return {
            title: st.name || b.name,
            color: online ? 0x3ba55c : 0x99aab5,
            description: online
              ? `🟢 Online · ${players.length}${st.max ? `/${st.max}` : ""} players`
              : st.state === "starting" ? "🟡 Starting…" : "🔴 Offline",
            fields: online && players.length ? [{ name: "Players", value: players.map(esc).join(", ").slice(0, 1000) }] : [],
            footer: st.version ? { text: `${st.loader || "Minecraft"} ${st.version}` } : undefined,
          };
        });
        await interaction.reply({ embeds, allowedMentions: { parse: [] } });
      },
    });
  }
}

// ---------------------------------------------------------------- start
client.once(Events.ClientReady, async () => {
  status("connected", client.user.tag);
  const p = manifest.presence || {};
  if (p.activity_text || (p.status && p.status !== "online")) {
    const type = ActivityType[p.activity_type] ?? ActivityType.Playing;
    const activity = p.activity_text
      ? type === ActivityType.Custom
        ? { name: "Custom Status", state: p.activity_text, type }
        : { name: p.activity_text, type }
      : null;
    client.user.setPresence({ status: p.status || "online", activities: activity ? [activity] : [] });
  }
  try {
    if (manifest.dev_guild_id) {
      const guild = await client.guilds.fetch(manifest.dev_guild_id);
      await guild.commands.set(definitions);
      log(`Registered ${definitions.length} command(s) in ${guild.name} (instant)`);
    } else {
      await client.application.commands.set(definitions);
      log(`Registered ${definitions.length} global command(s)`);
    }
  } catch (e) {
    log("Registering slash commands failed:", e.message || e);
  }
});

process.on("unhandledRejection", (e) => log("Unhandled error:", e && e.stack ? e.stack : e));

status("starting");
client.login(token).catch((e) => {
  const m = String((e && e.message) || e);
  if ((e && e.code === "TokenInvalid") || /invalid token/i.test(m)) fail("Discord rejected the token. Reset it in the Developer Portal and paste the new one into Tomahawk.");
  if ((e && e.code === "DisallowedIntents") || /disallowed intents|privileged intent/i.test(m)) {
    fail("This bot needs privileged intents (Message Content and/or Server Members). Turn them on in the Developer Portal → Bot → Privileged Gateway Intents.");
  }
  fail(m, 1);
});
