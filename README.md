# Tomahawk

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
├─ www\                         your sites
└─ tomahawk.json                settings
```

To hand-tune a site's Nginx config, add the line `# tomahawk:keep` to its file in `etc\nginx\sites\`.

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

Tomahawk does not ship Nginx, PHP, the databases, Node.js, Composer, Git, Adminer or phpMyAdmin. Each user's
copy downloads them from the source above, under that project's own license.
