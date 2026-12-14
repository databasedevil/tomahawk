// Demo data for running the UI in a normal browser (no Tauri backend).
const GB = 1024 ** 3;
const MB = 1024 ** 2;

const state = {
  running: { nginx: true, postgres: true, mariadb: false, mysql: false },
  settings: {
    www_dir: "C:\\Tomahawk\\www",
    tld: "test",
    http_port: 80,
    https_port: 443,
    https_default: true,
    nginx_version: "1.30.9",
    php_default: "8.4.15",
    php_workers: 4,
    php_base_port: 9100,
    node_version: "24.11.1",
    primary_db: "postgres",
    databases: {
      postgres: { enabled: true, version: "18.7", port: 5432 },
      mariadb: { enabled: false, version: null, port: 3306 },
      mysql: { enabled: false, version: null, port: 3307 },
    },
    adminer: true,
    phpmyadmin: false,
    auto_start: true,
    catalog_url: null,
    prefer_system_git: true,
    ca_trusted: true,
    path_integration: true,
    auto_update: true,
    dns_server: true,
    tomacraft: true,
    path_hosts: [],
    sites: { legacy: { php: "8.2.29", https: null, docroot: null }, docs: { parked: true } },
  },
  bots: [
    { id: "helper", name: "Helper", kind: "tomacord", path: "C:\\Tomahawk\\bots\\helper", running: true, state: "connected", detail: "Helper#4821",
      has_token: true, auto_start: true, token_env: null, start_command: null, detected_start: null, commands: 3, functions: 2 },
    { id: "music-bot", name: "music-bot", kind: "project", path: "D:\\code\\music-bot", running: false, state: "stopped", detail: "",
      has_token: true, auto_start: false, token_env: "BOT_TOKEN", start_command: null, detected_start: "npm start", commands: 0, functions: 0 },
    { id: "new-bot", name: "New Bot", kind: "tomacord", path: "C:\\Tomahawk\\bots\\new-bot", running: false, state: "no_token", detail: "Add the bot's token to start it",
      has_token: false, auto_start: false, token_env: null, start_command: null, detected_start: null, commands: 2, functions: 1 },
  ],
  manifest: {
    format: 1, name: "Helper", description: "Server helper", dev_guild_id: "112233445566778899",
    presence: { status: "online", activity_type: "Watching", activity_text: "the server" },
    commands: [
      { name: "ping", description: "Check that the bot is alive", options: [], mode: "simple", enabled: true,
        actions: [{ type: "reply", content: "Pong! 🏓", embed: null, ephemeral: false, channel_id: "", role_id: "", target: "", emoji: "" }] },
      { name: "verify", description: "Give yourself the Verified role", options: [], mode: "simple", enabled: true,
        actions: [
          { type: "add_role", content: "", embed: null, ephemeral: false, channel_id: "", role_id: "998877665544332211", target: "", emoji: "" },
          { type: "reply", content: "You're verified, {user}! ✅", embed: null, ephemeral: true, channel_id: "", role_id: "", target: "", emoji: "" },
        ] },
      { name: "roll", description: "Roll some dice", options: [{ name: "sides", description: "Sides on the die", kind: "integer", required: false }], mode: "code", enabled: true, actions: [] },
    ],
    functions: [
      { name: "welcome", event: "member_join", mode: "simple", enabled: true, contains: "", interval_minutes: 0, channel_id: "",
        actions: [{ type: "send", content: "", embed: { title: "Welcome!", description: "Say hi to {user}, member #{server.members} 🎉", color: "#ff6a3d", footer: "", image_url: "" }, ephemeral: false, channel_id: "", role_id: "", target: "", emoji: "" }] },
      { name: "gm", event: "message", mode: "simple", enabled: true, contains: "good morning", interval_minutes: 0, channel_id: "",
        actions: [{ type: "react", content: "", embed: null, ephemeral: false, channel_id: "", role_id: "", target: "", emoji: "☀️" }] },
    ],
  },
  sites: [
    { ...site("acme-store", "Laravel", "public", true), share: { port: 443, public: false, local_port: 18443 } },
    site("blog", "WordPress", "", true),
    { ...site("docs", "Static", "", false), parked: true },
    site("legacy", "PHP", "", true, "8.2.29"),
    site("marketing", "Craft CMS", "web", true),
  ],
};

function site(name, framework, sub, git, php) {
  const path = `C:\\Tomahawk\\www\\${name}`;
  return {
    name,
    domain: `${name}.test`,
    path,
    docroot: sub ? `${path}\\${sub}` : path,
    docroot_auto: true,
    framework,
    php: framework === "Static" ? "8.4.15" : php || "8.4.15",
    php_is_default: !php,
    https: true,
    is_git: git,
    uses_php: framework !== "Static",
    url: `https://${name}.test`,
  };
}

const jitter = (base, spread) => Math.max(0, base + (Math.random() - 0.5) * spread);

function overview() {
  const r = state.running;
  const svc = (id, group, label, version, running, ports, cpu, mem, procs, hint, enabled = true, installed = true) => ({
    id, group, label, version, installed, running, enabled, ports,
    cpu: running ? jitter(cpu, cpu) : 0,
    memory: running ? jitter(mem, mem * 0.1) : 0,
    processes: running ? procs : 0,
    hint,
  });
  return {
    root: "C:\\Tomahawk",
    services: [
      svc("nginx", "web", "Nginx", "1.30.9", r.nginx, [80, 443], 0.4, 14 * MB, 2, "Sites at *.test"),
      svc("php:8.4.15", "php", "PHP 8.4", "8.4.15", r.nginx, [9100, 9101, 9102, 9103], 2.1, 96 * MB, 4, "Default PHP · runs with the web server"),
      svc("php:8.2.29", "php", "PHP 8.2", "8.2.29", r.nginx, [9120, 9121, 9122, 9123], 0.6, 71 * MB, 4, "Used by some sites · runs with the web server"),
      svc("postgres", "db", "PostgreSQL · primary", "18.7", r.postgres, [5432], 0.8, 58 * MB, 7, "host 127.0.0.1 · port 5432 · user postgres · no password"),
      svc("mariadb", "db", "MariaDB", "11.8.5", r.mariadb, [3306], 0.3, 110 * MB, 1, "host 127.0.0.1 · port 3306 · user root · no password", false),
      svc("mysql", "db", "MySQL", null, false, [3307], 0, 0, 0, "host 127.0.0.1 · port 3307 · user root · no password", false, false),
    ],
    system: { cpu: jitter(14, 6), memory_used: 11.2 * GB, memory_total: 32 * GB, cpus: 16 },
    tomahawk_cpu: jitter(0.3, 0.2),
    tomahawk_memory: 38 * MB,
    disk: [
      { label: "Nginx", group: "components", bytes: 6 * MB },
      { label: "PHP", group: "components", bytes: 212 * MB },
      { label: "PostgreSQL", group: "components", bytes: 640 * MB },
      { label: "MariaDB", group: "components", bytes: 590 * MB },
      { label: "Node.js", group: "components", bytes: 98 * MB },
      { label: "Composer", group: "components", bytes: 3 * MB },
      { label: "PostgreSQL data", group: "databases", bytes: 1.4 * GB },
      { label: "MariaDB data", group: "databases", bytes: 180 * MB },
      { label: "acme-store", group: "sites", bytes: 742 * MB },
      { label: "blog", group: "sites", bytes: 96 * MB },
      { label: "docs", group: "sites", bytes: 12 * MB },
      { label: "legacy", group: "sites", bytes: 41 * MB },
      { label: "marketing", group: "sites", bytes: null },
      { label: "Logs", group: "other", bytes: 22 * MB },
    ],
    needs_setup: [],
    hosts_in_sync: true,
    ca_trusted: true,
  };
}

const components = () =>
  [
    ["nginx", "Nginx", ["1.30.9"], "1.30.9", false],
    ["php", "PHP", ["8.4.15", "8.2.29"], "8.4.15", true],
    ["postgres", "PostgreSQL", ["18.7"], "18.7", true],
    ["mariadb", "MariaDB", ["11.8.5"], "11.8.5", false],
    ["mysql", "MySQL", [], null, false],
    ["node", "Node.js", ["24.11.1"], "24.11.1", true],
    ["composer", "Composer", ["2.9.2"], "2.9.2", false],
    ["git", "Git", [], null, false],
    ["adminer", "Adminer", ["5.4.1"], "5.4.1", false],
    ["phpmyadmin", "phpMyAdmin", [], null, false],
  ].map(([kind, label, installed, active, multi_version]) => ({ kind, label, installed, active, multi_version }));

const releases = {
  php: [["8.5.1", null], ["8.4.15", null], ["8.3.29", null], ["8.2.29", null]],
  nginx: [["1.31.11", "Mainline"], ["1.30.9", "Stable"]],
  postgres: [["18.7", "Latest"], ["17.12", "Supported"], ["16.16", "Supported"]],
  mariadb: [["13.1.2", "Rolling"], ["12.3.1", "LTS"], ["11.8.5", "LTS"]],
  mysql: [["8.4.13", "LTS"], ["8.0.46", "Legacy"]],
  node: [["25.2.1", "Current"], ["24.11.1", "LTS · Krypton"], ["22.21.1", "LTS · Jod"]],
  composer: [["2.9.2", "Stable"]],
  git: [["2.52.0", "Latest"]],
  adminer: [["5.4.1", "Latest"]],
  phpmyadmin: [["5.2.3", "Latest"]],
};


// ---- TomaCraft demo data
const craftBase = { loader_version: null, last_error: null, eula_needed: false, motd: null, pid: null, uptime_secs: 0, java: null, jvm_args: "", jar: null,
  auto_start: false, restart_on_crash: true, adopted: false, bridge: null, cpu: null, memory_used: null, job: null, players: [], lan_address: null,
  backups: { enabled: true, every_hours: 6, keep: 10, only_if_played: true } };
const craft = {
  servers: [
    { ...craftBase, id: "survival", name: "Survival", path: "C:\\Tomahawk\\minecraft\\survival", backups_path: "C:\\Tomahawk\\minecraft-backups\\survival",
      loader: "paper", loader_label: "Paper", mc_version: "1.21.11", loader_version: "142", state: "running", players: ["Steve", "Alex_09"], max_players: 20,
      port: 25565, lan_address: "192.168.1.24", motd: "The Den · Survival", pid: 4242, uptime_secs: 15840, memory_mb: 4096, java_auto: 21, auto_start: true,
      addons: "plugins", cpu: 7.4, memory_used: 2.6 * GB, bridge: { bot: "helper", channel_id: "123456789012345678", chat: true, events: true } },
    { ...craftBase, id: "create-mod", name: "Create Mod", path: "C:\\Tomahawk\\minecraft\\create-mod", backups_path: "C:\\Tomahawk\\minecraft-backups\\create-mod",
      loader: "neoforge", loader_label: "NeoForge", mc_version: "1.21.1", loader_version: "21.1.77", state: "stopped", max_players: 10, port: 25566,
      lan_address: "192.168.1.24:25566", memory_mb: 6144, java_auto: 21, addons: "mods" },
    { ...craftBase, id: "family-bedrock", name: "Family (Bedrock)", path: "C:\\Tomahawk\\minecraft\\family-bedrock", backups_path: "C:\\Tomahawk\\minecraft-backups\\family-bedrock",
      loader: "bedrock", loader_label: "Bedrock", mc_version: "1.26.70.3", state: "stopped", max_players: 10, port: 19132, lan_address: "192.168.1.24:19132",
      memory_mb: 0, java_auto: 21, addons: null },
    { ...craftBase, id: "skyblock", name: "Skyblock", path: "C:\\Tomahawk\\minecraft\\skyblock", backups_path: "C:\\Tomahawk\\minecraft-backups\\skyblock",
      loader: "fabric", loader_label: "Fabric", mc_version: "26.4", state: "busy", job: "Downloading Java 25… 64%", max_players: null, port: 25567,
      lan_address: "192.168.1.24:25567", memory_mb: 2048, java_auto: 25, addons: "mods" },
  ],
  console: [
    "[18:41:02] [Server thread/INFO]: Starting minecraft server version 1.21.11",
    "[18:41:02] [Server thread/INFO]: Loading properties",
    "[18:41:03] [Server thread/INFO]: Starting Minecraft server on *:25565",
    "[18:41:05] [Server thread/INFO]: Preparing level \"world\"",
    "[18:41:09] [Server thread/INFO]: Done (6.214s)! For help, type \"help\"",
    "[18:52:30] [Server thread/INFO]: Steve joined the game",
    "[18:52:41] [Server thread/INFO]: <Steve> anyone up for the nether?",
    "[18:53:02] [Server thread/INFO]: Alex_09 joined the game",
    "[18:53:10] [Server thread/INFO]: <Alex_09> omw",
    "[18:53:12] [Server thread/INFO]: [Discord] <Ann> bring me some quartz!",
    "[19:02:44] [Server thread/INFO]: Steve has made the advancement [We Need to Go Deeper]",
    "[19:05:19] [Server thread/INFO]: Alex_09 was blown up by Creeper",
  ],
  props: [["motd", "The Den · Survival"], ["gamemode", "survival"], ["difficulty", "normal"], ["max-players", "20"], ["online-mode", "true"], ["pvp", "true"],
    ["white-list", "false"], ["view-distance", "10"], ["simulation-distance", "10"], ["level-name", "world"], ["level-seed", ""], ["server-port", "25565"],
    ["spawn-protection", "16"], ["allow-flight", "false"], ["hardcore", "false"], ["enable-command-block", "false"]],
};

const wait = (ms) => new Promise((r) => setTimeout(r, ms));

export async function mock(cmd, args) {
  await wait(120);
  switch (cmd) {
    case "overview": return overview();
    case "components": return components();
    case "available":
      return (releases[args.component] || []).map(([version, channel]) => ({ kind: args.component, version, channel, url: "" }));
    case "get_settings": return structuredClone(state.settings);
    case "save_settings": state.settings = args.settings; return null;
    case "sites": return structuredClone(state.sites);
    case "git_status": {
      const n = args.site.length;
      return { branch: n % 2 ? "main" : "develop", upstream: "origin/main", ahead: 0, behind: n % 3, changes: n % 4,
        remote_url: `git@github.com:acme/${args.site}.git`, last_commit: "a1b2c3d Fix checkout totals", last_commit_when: `${n} hours ago` };
    }
    case "git_branches": return ["main", "develop", "feature/new-theme"];
    case "git_pull": await wait(700); return "Fast-forward\n 3 files changed, 41 insertions(+), 8 deletions(-)";
    case "git_pull_all": await wait(900); return state.sites.filter((s) => s.is_git).map((s) => ({ site: s.name, ok: true, message: "Already up to date." }));
    case "git_version": return "git version 2.52.0.windows.1";
    case "start_service": state.running[args.id] = true; await wait(500); return null;
    case "stop_service": state.running[args.id] = false; await wait(400); return null;
    case "start_all": Object.assign(state.running, { nginx: true, postgres: true }); await wait(800); return null;
    case "stop_all": for (const k in state.running) state.running[k] = false; await wait(600); return null;
    case "log_files": return ["nginx-error.log", "php-8.4.15.log", "postgres.log"];
    case "log_tail": return `2026/12/13 10:02:11 [notice] 4120#2212: signal process started\n2026/12/13 10:02:12 [notice] using inherited sockets\n(demo log: ${args.name})`;
    case "app_info": return { version: "0.1.0", root: "C:\\Tomahawk", rootOverride: null };
    case "update_check": await wait(600); return { current: "0.4.0", available: "0.4.1", notes: "Faster site configs and bug fixes.", date: "2026-12-14" };
    case "site_error_counts": return { "acme-store": 3 };
    case "site_db": return args.site === "acme-store" ? { engine: "postgres", host: "127.0.0.1", port: 5432, name: "acme_store", user: "acme_store", password: "9f2c41d07a6b4e1d8c3a5f60b2e7d913", dsn: "pgsql:host=127.0.0.1;port=5432;dbname=acme_store", adminer_url: "https://adminer.test/?pgsql=127.0.0.1:5432&username=acme_store&db=acme_store" } : null;
    case "site_db_create": await wait(700); return { engine: args.engine, host: "127.0.0.1", port: 5432, name: args.site.replace(/-/g, "_"), user: args.site.replace(/-/g, "_"), password: "0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e", dsn: `pgsql:host=127.0.0.1;port=5432;dbname=${args.site.replace(/-/g, "_")}`, adminer_url: null };
    case "site_log": return args.kind === "php" ? "[13-Dec-2026 18:02:11 UTC] PHP Fatal error:  Uncaught Error: Call to undefined function cart_total() in C:\\Tomahawk\\www\\acme-store\\app\\Checkout.php:42\n[13-Dec-2026 18:05:40 UTC] PHP Warning:  Undefined array key \"sku\" in C:\\Tomahawk\\www\\acme-store\\app\\Cart.php on line 17" : "127.0.0.1 - - [13/Dec/2026:18:05:40 +0000] \"GET / HTTP/2.0\" 200 5120";
    case "dns_test": await wait(400); return "Windows resolves *.test to this computer through Tomahawk.";
    case "tailscale_overview": await wait(300); return {
      status: { installed: true, state: "running", detail: null, dns_name: "den-pc.tail1234.ts.net", ips: ["100.101.102.103"], tailnet: "den@example.com",
        magic_dns: true, https: true, funnel: true, login_url: null, version: "1.90.1" },
      shares: state.sites.filter((s) => s.share).map((s) => ({ site: s.name, port: s.share.port, public: s.share.public, url: `https://den-pc.tail1234.ts.net${s.share.port === 443 ? "" : ":" + s.share.port}/` })) };
    case "site_share": { await wait(700); const s = state.sites.find((x) => x.name === args.site);
      if (args.mode === "off") { delete s.share; return { url: null, approval_url: null, note: null }; }
      const port = s.share?.port ?? 8443; s.share = { port, public: args.mode === "public", local_port: 18444 };
      return { url: `https://den-pc.tail1234.ts.net${port === 443 ? "" : ":" + port}/`, approval_url: null, note: args.mode === "public" ? "Public links can take up to 10 minutes to start working." : null }; }
    case "tomacraft_enable": state.settings.tomacraft = args.on; return null;
    case "craft_servers": return structuredClone(craft.servers);
    case "craft_versions": await wait(300); return args.loader === "bedrock" ? ["1.26.70.3"] : ["26.4", "26.3", "26.2", "26.1.2", "1.21.11", "1.21.10", "1.21.8", "1.21.4", "1.21.1", "1.20.6", "1.20.4", "1.20.1", "1.19.4", "1.18.2", "1.16.5", "1.12.2"];
    case "craft_create": { const id = args.req.name.toLowerCase().replace(/[^a-z0-9]+/g, "-"); craft.servers.push({ ...craftBase, id, name: args.req.name, path: `C:\\Tomahawk\\minecraft\\${id}`, backups_path: "", loader: args.req.loader, loader_label: args.req.loader, mc_version: args.req.mc_version, state: "busy", job: "Downloading… 12%", port: 25568, memory_mb: args.req.memory_mb || 2048, java_auto: 21, addons: null }); return id; }
    case "craft_start": { const x = craft.servers.find((v) => v.id === args.id); if (x) { x.state = "running"; x.pid = 1; } return null; }
    case "craft_stop": { const x = craft.servers.find((v) => v.id === args.id); if (x) { x.state = "stopped"; x.pid = null; x.players = []; } return null; }
    case "craft_console": return args.after > 0 ? { lines: [], next: craft.console.length } : { lines: craft.console.map((l, i) => [i + 1, l]), next: craft.console.length };
    case "craft_properties": return structuredClone(craft.props);
    case "craft_jars": return ["paper.jar"];
    case "craft_players": return { online: ["Steve", "Alex_09"], running: true, bedrock: false, allow_list_on: true, allow_list: ["Alex_09", "Ann_B", "Steve"], ops: ["Steve"], banned: [{ name: "Griefer42", reason: "Burned down spawn" }], can_ban: true };
    case "craft_backups": return [
      { name: "survival 2026-12-13 18-00-00 auto.zip", size: 182 * MB, created: 1797202800, auto: true },
      { name: "survival 2026-12-13 12-00-00 auto.zip", size: 179 * MB, created: 1797181200, auto: true },
      { name: "survival 2026-12-12 21-14-09 manual.zip", size: 171 * MB, created: 1797127000, auto: false } ];
    case "craft_addons": return [
      { file: "EssentialsX-2.21.2.jar", title: "EssentialsX", version: "2.21.2", project_id: "hXiIvTyT", enabled: true, size: 1.2 * MB },
      { file: "LuckPerms-Bukkit-5.5.17.jar", title: "LuckPerms", version: "5.5.17", project_id: "Vebnzrzj", enabled: true, size: 2.1 * MB },
      { file: "Chunky-Bukkit-1.4.40.jar", title: "Chunky", version: "1.4.40", project_id: "fALzjamp", enabled: false, size: 0.3 * MB } ];
    case "craft_addon_search": case "craft_modpacks": await wait(400); return { total: 3, hits: [
      { project_id: "a1", slug: "worldedit", title: args.query ? `${args.query} (top match)` : "WorldEdit", description: "In-game map editor: build, sculpt and fix terrain quickly.", author: "EngineHub", icon_url: null, downloads: 9400000, installed: false },
      { project_id: "Vebnzrzj", slug: "luckperms", title: "LuckPerms", description: "A permissions plugin for Minecraft servers.", author: "Luck", icon_url: null, downloads: 6100000, installed: true },
      { project_id: "a3", slug: "coreprotect", title: "CoreProtect", description: "Fast, efficient block logging, rollback and restore.", author: "Intelli", icon_url: null, downloads: 2300000, installed: false } ] };
    case "craft_java": return [[21, "jdk-21.0.13.1+2"], [25, "jdk-25.0.1+8"]];
    case "bots": return structuredClone(state.bots);
    case "bot_manifest": return structuredClone({ ...state.manifest, name: state.bots.find((b) => b.id === args.id)?.name ?? "Bot" });
    case "bot_save_manifest": state.manifest = args.manifest; await wait(300); return args.manifest;
    case "bot_code": return "// /roll: Roll some dice\nmodule.exports = async (interaction, ctx) => {\n  const sides = interaction.options.getInteger(\"sides\") ?? 6;\n  const n = 1 + Math.floor(Math.random() * sides);\n  await interaction.reply(`🎲 You rolled **${n}** (d${sides})`);\n};\n";
    case "bot_identity": return { user_id: "123456789012345678", username: args.id === "helper" ? "Helper" : "Music", avatar_url: null, application_id: "123456789012345678",
      invite_url: "https://discord.com/oauth2/authorize?client_id=123456789012345678&scope=bot+applications.commands&permissions=268520512",
      developer_portal_url: "https://discord.com/developers/applications/123456789012345678/bot", intent_message_content: false, intent_members: true, intent_presence: false };
    case "bot_start": { const b = state.bots.find((x) => x.id === args.id); if (b) { b.running = true; b.state = "connected"; } await wait(400); return null; }
    case "bot_stop": { const b = state.bots.find((x) => x.id === args.id); if (b) { b.running = false; b.state = "stopped"; } return null; }
    case "bot_create": { const id = args.name.toLowerCase().replace(/[^a-z0-9]+/g, "-"); state.bots.push({ id, name: args.name, kind: "tomacord", path: "", running: false, state: "no_token", detail: "", has_token: false, auto_start: false, commands: 2, functions: 1 }); return id; }
    case "regenerate": await wait(500); return "Regenerated 5 site configs (4 PHP, 1 static); nginx -t passed and nginx reloaded";
    case "site_setup_commands": return ["composer install", "npm install"];
    case "create_site": {
      const s = site(args.name.toLowerCase().replace(/[^a-z0-9]+/g, "-"), args.gitUrl ? "PHP" : "PHP", "", !!args.gitUrl);
      state.sites.push(s); await wait(600); return s;
    }
    case "delete_site": state.sites = state.sites.filter((s) => s.name !== args.name); return null;
    default: await wait(300); return null;
  }
}
