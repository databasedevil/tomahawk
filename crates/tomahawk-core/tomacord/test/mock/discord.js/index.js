// Minimal stand-in for discord.js 14, enough to drive runtime.js in tests.
const EventEmitter = require("events");
const GatewayIntentBits = { Guilds: 1, GuildMembers: 2, GuildMessages: 512, GuildMessageReactions: 1024, DirectMessages: 4096, MessageContent: 32768 };
const Events = { ClientReady: "clientReady", InteractionCreate: "interactionCreate", MessageCreate: "messageCreate", GuildMemberAdd: "guildMemberAdd", GuildMemberRemove: "guildMemberRemove", MessageReactionAdd: "messageReactionAdd" };
const ActivityType = { Playing: 0, Streaming: 1, Listening: 2, Watching: 3, Custom: 4, Competing: 5 };
const ApplicationCommandOptionType = { String: 3, Integer: 4, Boolean: 5, User: 6, Channel: 7, Role: 8, Number: 10 };
const Partials = { User: 0, Channel: 1, GuildMember: 2, Message: 3, Reaction: 4 };
const MessageFlags = { Ephemeral: 64 };
const sent = [];
class Client extends EventEmitter {
  constructor(opts) {
    super();
    this.options = opts;
    this.registered = null;
    this.user = { id: "1", tag: "TestBot#0001", username: "TestBot", setPresence: (p) => (this.presence = p) };
    this.application = { commands: { set: async (defs) => (this.registered = defs) } };
    this.channels = { fetch: async (id) => ({ id, send: async (p) => sent.push({ to: `channel:${id}`, ...p }) }) };
    global.__client = this;
  }
  async login(token) {
    if (token === "bad") { const e = new Error("An invalid token was provided."); e.code = "TokenInvalid"; throw e; }
    setImmediate(() => this.emit(Events.ClientReady, this));
    return token;
  }
}
module.exports = { Client, GatewayIntentBits, Events, ActivityType, ApplicationCommandOptionType, Partials, MessageFlags, __sent: sent };
