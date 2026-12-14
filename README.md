# Tomahawk

*by DigitalSerpent*

A local web development stack for Windows, in the spirit of XAMPP: **Nginx**, multiple **PHP** versions,
**PostgreSQL** (primary), **MariaDB** and **MySQL** (for legacy projects), **Node.js** and **Composer**, managed from one modern desktop app.

Built with Rust ([Tauri 2](https://tauri.app)) and Svelte. The installer is small because the servers themselves are
downloaded on demand from their official sources.

## Features

| | |
|---|---|
| **Sites** | Every folder in `C:\Tomahawk\www` is a site at `https://<folder>.test`. Hosts-file entries and Nginx config are generated automatically. |
| **Pretty links** | PHP apps route unknown paths to `index.php` (Laravel, WordPress, Symfony, Craft…); static sites map `/about` to `about.html`. The public folder (`public`, `web`, `public_html`…) is detected. |
| **PHP versions** | Install several side by side and pick one per site. Each version has its own `php.ini` with common extensions on. |
| **Databases** | PostgreSQL by default; MariaDB and MySQL available and off unless enabled. Each major version keeps its own data folder. |
| **Local HTTPS** | A private certificate authority, created on your machine, signs a certificate for each site. Trusting it is one Windows prompt. |
| **Git per site** | Clone a repo straight into a new site; pull, fetch and switch branches for each site separately, or pull all of them at once. |
| **Resource monitor** | Live CPU and RAM per service, plus disk usage for components, databases and each site. |
| **Admin tools** | Adminer (all three databases) and phpMyAdmin (MariaDB/MySQL), both off by default. |
| **Command line** | “Open terminal” in any site with its PHP, Node, Composer and Git first on PATH. Optionally adds `php`, `composer`, `node`, `npm` to your user PATH. |
| **Tray** | Closing the window keeps Tomahawk and your services running in the tray. |
| **Tailscale sharing** | Open a site from your other devices at this PC's Tailscale name over HTTPS, or give it a public link with Funnel. |
| **TomaCraft** | Optional: Minecraft servers (Java and Bedrock) with backups, a Modrinth browser, a player panel and a Discord relay. |

## TomaCord: Discord bots

The **TomaCord** screen creates, imports and runs Discord bots on Tomahawk's Node.js.

- **Create** a bot from a starter (`/ping`, `/hello`, and a welcome function). Each slash command or event
  function is either a list of **actions** (reply, send to a channel, DM, add/remove a role, react, with
  embeds and placeholders such as `{user}`, `{server}`, `{option.name}`) or **code**: a JavaScript file edited
  in Tomahawk that receives the discord.js interaction or event plus `ctx` (`client`, `discord`, `store`,
  `render`, `log`).
- **Functions** run on events: a message (optionally only when it contains some text), a member joining or
  leaving, a reaction, a timer, or startup. Required gateway intents are switched on automatically, and
  Tomahawk warns when the Developer Portal setting for a privileged intent is off.
- **Import** an existing bot folder (run in place; Node projects use their `npm start`, `main` or `index.js`),
  clone one from Git, or open a `.tomacord` file. **Export** a TomaCord bot as a `.tomacord` file to share it.
  Exports never contain the token.
- **Identity:** rename the bot, change its avatar, and get its invite link from the Overview tab.
- **Tokens** are checked with Discord, then stored in Windows Credential Manager (*Tomahawk TomaCord*). Bots
  receive them in `DISCORD_TOKEN` (plus a variable you name for project bots).
- **Running:** bots restart automatically if they crash (and stop retrying after 5 crashes in 2 minutes or on a
  bad token / missing intent), can start with **Start all**, and show CPU and RAM like other services.
  Output is in `logs\bot-<name>.log`.

TomaCord bots live in `C:\Tomahawk\bots\<name>\` (`tomacord.json`, `commands\`, `functions\`, `data.json`).
The runtime and discord.js 14 are installed once into `bots\_runtime` the first time a bot starts.

## TomaCraft: Minecraft servers

Turn it on in **Components → Extras → TomaCraft**; it then appears in the sidebar.

- **Create** a Vanilla, Paper, Purpur, Fabric, Forge, NeoForge or Bedrock server: pick the type and Minecraft
  version (looked up live from Mojang, PaperMC, Purpur, Fabric, Forge, NeoForge), the memory, and a new or
  existing world (a world folder or .zip, e.g. from `%APPDATA%\.minecraft\saves`). The Minecraft EULA has to be
  accepted; Tomahawk writes `eula.txt` for you. Java servers get the right Java automatically (Eclipse Temurin
  8/11/17/21/25 from Adoptium, kept in `bin\java\<major>`); Forge and NeoForge run their own installers.
- **Import** an existing server folder (used where it is, or copied in), a **Modrinth modpack** (search Modrinth,
  or open a `.mrpack`; only server-side files are downloaded, each checked against its hash), or a **CurseForge
  server pack** `.zip` (Forge/NeoForge installers and ServerPackCreator `variables.txt` are handled). The type and
  version are detected from the files.
- **Console**: live output, commands with history. **Start/Stop/Restart** send `stop` so the world is saved;
  a server that crashes after starting is restarted (up to 3 times in 10 minutes). Quitting or updating Tomahawk
  stops servers the same way, and an update starts them again afterwards.
- **Players**: who's online (kick, op, ban), allow list (on/off, add/remove), operators and bans. While a Java
  server is stopped the files are edited directly (UUIDs from Mojang).
- **Plugins / Mods** (Paper, Purpur, Fabric, Forge, NeoForge): search Modrinth for ones that fit the server's
  loader and version, install with required dependencies, turn off or remove.
- **Backups**: on demand or every few hours (skipped when nobody played), keeping the last N; safe while the
  server runs (`save-off`/`save-all flush` on Java, `save hold`/`save query` on Bedrock). **Restore** backs up the
  current world first. Backups are in `C:\Tomahawk\minecraft-backups\<server>\`.
- **Discord**: relay a server to a channel through a TomaCord bot: chat both ways, joins, leaves, deaths,
  advancements and start/stop, plus a `/minecraft` command that shows who's online. Chat from Discord needs the
  bot's *Message Content* intent. Bedrock servers don't log in-game chat, so only Discord → game chat works there.
- **Settings**: memory, Java version, extra JVM arguments, port, start with *Start all*, and the common
  `server.properties` options (plus every other key). **Change version** installs another Minecraft version in
  place (back up first: worlds can't be downgraded).

Servers live in `C:\Tomahawk\minecraft\<server>\`; their consoles are also logged to `logs\tomacraft\`.
Windows asks once whether Java (or the Bedrock server) may accept connections; allow it on private networks so
friends on your network can join at the address shown in the server's page.

## Site names without admin prompts

By default each new site is added to the Windows hosts file, which needs an administrator prompt. In
**Settings → System integration → Stop the prompts** Tomahawk switches to its own small name server: Windows
sends only `.test` lookups to it (through a Name Resolution Policy rule, added with one administrator
prompt), and every `*.test` name then points at this computer with no more prompts. Other names are
unaffected. **Use hosts file** switches back. The name server runs inside Tomahawk, so keep it running
(it lives in the tray) for `.test` names to resolve.

## Sharing sites with Tailscale

If the Tailscale app is installed and signed in, a site's settings (Sites → ⚙) have **Share with Tailscale**:

- **My tailnet**: the site opens at `https://<this-pc>.<tailnet>.ts.net/` (or `:8443`, `:10000`, `:9443`…) from
  any device signed in to your tailnet, with a real certificate from Tailscale. PHP sees who is visiting as
  `HTTP_TAILSCALE_USER_LOGIN` / `HTTP_TAILSCALE_USER_NAME`.
- **Public**: the same address on the internet, through Tailscale Funnel (ports 443, 8443 and 10000, so three
  public sites at a time). New public names can take up to 10 minutes to resolve.

The first time, Tailscale may ask for HTTPS certificates (and, for public links, Funnel) to be turned on for your
tailnet; Tomahawk shows the link to approve it. Behind the scenes Tomahawk runs `tailscale serve` / `tailscale funnel`
for the site's port and adds a private Nginx listener on `127.0.0.1:18443+` for that site, which tells PHP the
request is HTTPS. Only the ports Tomahawk uses are changed; your other Serve settings stay. Shares are restored
when the web server starts and listed under **Settings → Tailscale**. Apps that store their own address
(WordPress's site URL, Laravel's `APP_URL`) may redirect visitors back to the `.test` name.

## Path-mode host names

Off by default. In **Settings → Sites → Path-mode host names** you can add host names (for example this PC's
Tailscale name, or a name on your LAN). Each one serves **every site** at `http(s)://<name>/<folder>/`, the way
XAMPP serves `localhost/<folder>`, from your configured web root.

- Each site's block is generated from the same data as its `<folder>.test` config, moved under `/<folder>/`:
  web root, `.htaccess` rewrites, headers and deny rules, the default deny list, per-file cache headers, PHP version
  and workers, upload/time limits and streaming. A parked site answers 503. `/` lists the sites; anything outside
  a site folder is 404.
- A safety net applies to everything under the name, whatever a site allows: hidden files (`.git`, `.env`…),
  database/dump/backup/log files, and `composer.json` / `package.json`.
- **Behind HTTPS proxy**: turn this on when something else terminates HTTPS and forwards plain HTTP to Tomahawk
  (e.g. `tailscale serve --bg 80`). PHP is then told the request is HTTPS (`HTTPS=on`,
  `X-Forwarded-Proto: https`). Without it, the name is also served over HTTPS with a certificate from Tomahawk's
  local certificate authority.
- Redirects are relative, so the proxy's scheme and port are kept. Apps that build absolute links from `/`
  (rather than their own folder) need their base path set to `/<folder>/`.

> **Only use path mode on networks you trust (your LAN or tailnet).** It exposes every site in the web root under
> one name, to anyone who can reach this PC on it. The same deny rules apply as for `.test` sites, but nothing
> more: there is no login in front of it.

The generated config is `etc\nginx\sites\_path-<name>.conf` (add `# tomahawk:keep` to hand-tune it).

## Per-site databases and logs

- In a site's settings, **Create database** makes a PostgreSQL, MariaDB or MySQL database and user just for that
  site (named after it). The password is kept in Windows Credential Manager (*Tomahawk databases*); the settings
  show it with a copy button, the PDO connection string, and an **Open in Adminer** link.
- Each site logs separately to `logs\sites\<domain>.php.log` (PHP errors), `.error.log` (server errors) and
  `.access.log` (requests). The logs button on a site's row shows them, and sites with PHP fatal or parse errors
  today get a red badge.

## Updates

Tomahawk checks for a new version each time it starts and installs it on its own (turn this off in
**Settings → Updates**, which also has a **Check for updates** button). Nginx and the databases keep running
during an update; PHP workers and bots that were running are restarted when Tomahawk reopens.

Updates are published to the public `databasedevil/tomahawk-releases` repository (installers and
`latest.json` only; the source stays private) and are signed: Tomahawk only installs files signed with
the project's updater key.

**To release a version:** on github.com open this repo's **Releases → Draft a new release**, type a new tag
such as `v0.4.1` (“Create new tag on publish”, target `main`), write the notes and publish. Pushing a tag
from git works too. The build uses the tag as the version number, signs the installer and publishes it to
`tomahawk-releases` with those notes (about 10–15 minutes). Each new tag must be a higher version than the last.

## Parking sites

**Park** a site (the stop button on its row in **Sites**) to switch it off without deleting anything: Nginx
answers every request for it with a short “parked” page (HTTP 503), no files are served and none of its
code runs. Its PHP version isn't started unless another site uses it. Unpark it to serve it again.

## Installing

1. Open the repository's **Actions** tab, select the latest successful **Build Windows installer** run, and download the
   **Tomahawk-installer** artifact. Tagged versions (`v0.1.0`, …) are also published under **Releases**.
2. Run `Tomahawk_x.y.z_x64-setup.exe`. It installs for the current user and needs no administrator rights.
3. Open Tomahawk and click **Install recommended stack**, then **Start all**.

Windows will ask for confirmation in two places:
- **Administrator prompt** when site addresses are added to `C:\Windows\System32\drivers\etc\hosts`. Tomahawk restarts itself
  elevated for that one step (`tomahawk.exe --apply-hosts`) and only ever rewrites its own marked block.
- **Certificate prompt** when you choose *Trust certificate*. The CA goes into your *user* certificate store, not the machine store.

## Default connection details

| Engine | Host | Port | User | Password |
|---|---|---|---|---|
| PostgreSQL | 127.0.0.1 | 5432 | `postgres` | none (trust auth) |
| MariaDB | 127.0.0.1 | 3306 | `root` | none |
| MySQL | 127.0.0.1 | 3307 | `root` | none |

All services listen on `127.0.0.1` only. These defaults are for local development and must never be used on a server.

## Folder layout

```text
C:\Tomahawk
├─ bin\<component>\<version>\   downloaded components
├─ bin\shims\                   php.cmd, composer.cmd, node.cmd, npm.cmd …
├─ data\<engine>\<major>\       database data
├─ etc\nginx\                   nginx.conf and sites\*.conf (generated)
├─ etc\php\<version>\php.ini    yours to edit; Tomahawk won't overwrite it
├─ etc\tls\                     local CA and site certificates
├─ logs\                        service logs (also shown in the app)
├─ minecraft\<server>\          TomaCraft servers
├─ minecraft-backups\<server>\  their backups
├─ www\                         your sites
└─ tomahawk.json                settings
```

To hand-tune a site's Nginx config, add the line `# tomahawk:keep` to its file in `etc\nginx\sites\`.

## How site configs are generated

- **PHP or static:** a site counts as PHP if any `.php` file is in its web root or one folder below. Sites with
  `index.php` route unknown paths to it (front controller). Sites with `index.html` plus scripts such as `api.php`
  serve files directly, with `/about` → `about.html`. Static sites never execute or serve `.php` files.
- **`.htaccess` is translated** beyond deny rules: `Header set/setifempty/add` (site-wide, or per
  `<Files>`/`<FilesMatch>` for things like `Cache-Control: no-cache` on the app shell; `setifempty` only when the
  app didn't send that header, `set` replaces the app's), `php_value`/`php_flag` (sent as `PHP_VALUE`, with a
  matching upload limit and timeout), `AddType`, `DirectoryIndex` and simple `RewriteRule`s. Lines that can't be
  translated are listed as comments at the top of the site's config.
- **`.htaccess` deny rules are translated:** `Require all denied` / `Deny from all` in `X/.htaccess` blocks `/X/`;
  denying `<Files>` / `<FilesMatch>` blocks, `RewriteRule … - [F]` and `RedirectMatch 403/404` become regex blocks.
- **Default deny list on every site:** the folders `data lib tools jobs tmp sessions config quarantine logs vendor`,
  files ending in `.sqlite .sqlite3 .db .sql .bak .log .ini .lock .env`, `composer.json/lock` and
  `package(-lock).json`. A site that really serves one of those folders can opt out in its settings (*Allowed folders*)
  or with a `# tomahawk:allow <dir>` line in its config file, which is kept when configs are regenerated.
- All deny rules come before the PHP location, match case-insensitively, and return 404.
- **Shared folder:** if `www\_shared` exists, every site serves it at `/_shared/` (its PHP runs with the default
  PHP), except `/_shared/mirror-data/`. Folders starting with `_` are never sites themselves.
- **Streaming:** on automatically when a site's PHP sends `text/event-stream` or `X-Accel-Buffering`; otherwise turn on *Stream PHP output* in a site's settings (or add `# tomahawk:stream`) to disable nginx
  buffering and gzip for its PHP responses. Tomahawk's `php.ini` sets `output_buffering = Off`.
- **PHP workers:** 8 php-cgi workers per PHP version by default; each restarts after 500 requests. A site
  whose `.htaccess` sets PHP options (`php_value`, `php_flag`) gets its own smaller set of workers started with
  those options, so they can never carry over to another site's requests.
- **Underscore scripts** such as `_test.php` or `_debug.php` are blocked on every site and in `/_shared/`
  (they're usually one-off tools). Allow them for one site by listing `_` under its *Allowed folders*.

Use **Sites → Regenerate configs** after changing files such as `.htaccess`: it rewrites every config, runs
`nginx -t`, and reloads nginx.

## In-house download catalog

By default, components come from their official sources (windows.php.net, nodejs.org, the MariaDB REST API,
getcomposer.org, GitHub releases, nginx.org, EDB for PostgreSQL, and cdn.mysql.com). To serve them from your own
mirror, host a `catalog.json` and enter its URL under **Settings → Advanced**. Any component listed there replaces the
official source:

```json
{
  "php": [{ "version": "8.4.15", "url": "https://intranet.example/tomahawk/php-8.4.15-nts-Win32-vs17-x64.zip", "sha256": "…" }],
  "nginx": [{ "version": "1.30.9", "channel": "Stable", "url": "https://intranet.example/tomahawk/nginx-1.30.9.zip" }]
}
```

URLs can also be UNC paths (`\\server\share\file.zip`). Any single version can also be installed from a URL or file
through **Components → Add version → Install a different version**.

The built-in list for Nginx, PostgreSQL and MySQL is in `crates/tomahawk-core/catalog.json`; update it when new versions ship.

## Development

Requirements: Rust (stable), Node.js 22, and on Windows the WebView2 runtime (preinstalled on Windows 10/11).

```powershell
npm install
npm run tauri dev               # run the app with hot reload
cargo test -p tomahawk-core     # engine tests
npm run tauri build -- --bundles nsis   # build the installer
```

`npm run dev` on its own serves the UI in a normal browser with demo data, which is handy for UI work on any OS.

### Project structure

```text
crates/tomahawk-core/   engine: downloads, configs, processes, TLS, hosts, Git, monitoring (no UI code)
src-tauri/              desktop app: window, tray, commands the UI calls
ui/                     Svelte interface
.github/workflows/      Windows build: tests, installer artifact, releases on v* tags
```

## Licensing of bundled components

Tomahawk does not ship Nginx, PHP, the databases, Node.js, Composer, Git, Adminer, phpMyAdmin, Java or any
Minecraft server software. Each user's
copy downloads them from the source above, under that project's own license.
