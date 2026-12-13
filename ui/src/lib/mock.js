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
    sites: { legacy: { php: "8.2.29", https: null, docroot: null } },
  },
  sites: [
    site("acme-store", "Laravel", "public", true),
    site("blog", "WordPress", "", true),
    site("docs", "Static", "", false),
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
