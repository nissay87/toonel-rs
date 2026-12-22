<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/banner-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/banner-light.svg">
  <img alt="toonel-rs: one local proxy, many exits. You pick the country per connection." src="docs/assets/banner-light.svg" width="100%">
</picture>

<br>

[![CI](https://github.com/nissay87/toonel-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/nissay87/toonel-rs/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/nissay87/toonel-rs?display_name=tag&sort=semver)](https://github.com/nissay87/toonel-rs/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-2ea44f.svg)](LICENSE)
![Rust 1.74+](https://img.shields.io/badge/rust-1.74%2B-dea584?logo=rust&logoColor=white)
![Platforms](https://img.shields.io/badge/prebuilt%20binaries-Windows%20%7C%20Linux-5b6878)
![Dependencies](https://img.shields.io/badge/dependencies-0-2ea44f)

**[Website](https://nissay87.github.io/toonel-rs/)** &nbsp;|&nbsp;
**[Download](https://github.com/nissay87/toonel-rs/releases/latest)** &nbsp;|&nbsp;
**[Run from source](#run-from-source)** &nbsp;|&nbsp;
**[Troubleshooting](#troubleshooting)** &nbsp;|&nbsp;
**[Source code tour](#source-code-tour)**

</div>

---

toonel-rs is a small program that runs a **proxy on your own computer** (`127.0.0.1:1080`) and sends each connection
out through an **exit location you choose**: a country-pinned Tor exit, a server of your own reached over SSH,
Cloudflare WARP, any SOCKS5 or HTTP proxy, or a list of free public proxies that it downloads, tests and replaces for you.

It is a modern, from-scratch rewrite of the idea behind the old **Toonel.net** Java client (a local HTTP proxy with a
web interface and a port-mapping table). Toonel's servers are gone, so this version keeps the local side and replaces
the dead backend with exits that exist today.

> [!NOTE]
> toonel-rs is an independent project. It is not affiliated with Toonel.net, and it reuses none of that program's code or protocol.

## Contents

- [Features](#features)
- [Install a ready-made binary](#install-a-ready-made-binary)
- [Run from source](#run-from-source)
- [Your first run, step by step](#your-first-run-step-by-step)
- [Using the proxy](#using-the-proxy)
- [Upstream types in depth](#upstream-types-in-depth)
- [Configuration reference](#configuration-reference)
- [Command line reference](#command-line-reference)
- [The status page](#the-status-page)
- [How it works](#how-it-works)
- [Source code tour](#source-code-tour)
- [Tests](#tests)
- [Troubleshooting](#troubleshooting)
- [Security and limits](#security-and-limits)
- [Roadmap ideas](#roadmap-ideas)
- [Contributing](#contributing) and [License](#license)

## Features

| Area | What you get |
|---|---|
| **One port, two protocols** | SOCKS5 and HTTP proxy (both `CONNECT` and plain `GET http://...`) on the same port. The first byte of each connection decides which one the client speaks. |
| **Pick the country per connection** | Put a location in the proxy user name: `curl -x socks5h://de:x@127.0.0.1:1080 ...`. Works for SOCKS5 user/password and HTTP `Proxy-Authorization`. A default location can be set in the config or on the status page. |
| **Many kinds of exit** | `tor` (country-pinned), `ssh` (your own server), `socks5`, `http`, free public lists (`[[source]]`), and `direct`. |
| **Free public proxies, verified** | Downloads a list, tests each candidate by fetching a real page through it, keeps the fastest few, drops dead ones and refills automatically. |
| **Failover** | If an exit fails, the next one is tried (up to four per connection). An exit goes DOWN after two failures in a row and comes back by itself when its health probe passes. |
| **Three selection strategies** | `fastest` (lowest measured latency), `round-robin`, or `failover` (config order). |
| **Your servers first** | Free public proxies are only used after your own upstreams, never mixed in by accident. |
| **Managed child processes** | `ssh -N -D` and `tor` are started for you, restarted with back-off if they die, and stopped on Ctrl+C. |
| **Port mappings** | Toonel's `local;host;remote` table lives on as `[[map]]`: forward a local port to `host:port` through a chosen location. |
| **Status page and JSON** | `http://127.0.0.1:7999/` shows every upstream, its real destination address, latency, traffic and last error. Switch the default location with one click. |
| **Safe defaults** | Binds to loopback only, warns if you change that, refuses foreign `Host` headers and cross-site form posts on the status page. DNS is resolved at the exit (no local DNS leak). |
| **No dependencies** | Pure Rust standard library. Builds anywhere Rust builds, and the whole program is about 2,700 lines including tests. |
| **Tested** | Unit tests plus end-to-end tests that run the real proxy against fake SOCKS5 "locations" on localhost. |

## Double-click to start

Run `toonel-rs.exe` (or `./toonel-rs` on Linux) with **no arguments**, or just double-click it. On first start it creates `toonel.toml` next to the program with the free proxy lists enabled, starts the proxy on `127.0.0.1:1080`, and opens the control page at `http://127.0.0.1:7999/` in your browser. The page shows your proxy address, lets you pick the exit country, and shows every exit live, in a dark or light theme. Keep the console window open while you use it; closing it stops the tunnel.

toonel-rs is a background proxy with a browser-based control page, not a native desktop window. Building a native GUI would need extra libraries, and this project deliberately has none.

## Install a ready-made binary

Every tagged release has binaries for Windows and Linux, built by [GitHub Actions](.github/workflows/release.yml):

| System | File on the [Releases page](https://github.com/nissay87/toonel-rs/releases/latest) |
|---|---|
| Windows 10/11 (64-bit) | `toonel-rs-<version>-windows-x86_64.zip` |
| Linux (64-bit, static, runs on any distribution) | `toonel-rs-<version>-linux-x86_64.tar.gz` |

There is no prebuilt macOS binary; on a Mac, [run it from source](#run-from-source) (it uses only the standard library). Each archive contains the program, this README, the licence and `config.example.toml`. A `SHA256SUMS.txt` file is attached to the release so you can check your download.

<details>
<summary><b>Windows</b></summary>

1. Download the `.zip` and use **Extract All**.
2. Open PowerShell in the extracted folder and run:
   ```powershell
   copy config.example.toml toonel.toml
   .\toonel-rs.exe check -c toonel.toml --wait 60
   .\toonel-rs.exe run -c toonel.toml
   ```
3. If Windows SmartScreen says the app is unrecognised, choose **More info**, then **Run anyway**. The program is not code-signed. If you do not trust the download, [build it from source](#run-from-source).
4. If Windows Defender Firewall asks, allow **private networks** only. The proxy listens on loopback and does not need inbound access.
</details>

<details>
<summary><b>Linux</b></summary>

```sh
tar -xzf toonel-rs-*-linux-x86_64.tar.gz
cd toonel-rs-*-linux-x86_64/
chmod +x ./toonel-rs
cp config.example.toml toonel.toml
./toonel-rs check -c toonel.toml --wait 60
./toonel-rs run -c toonel.toml
```
</details>

## Run from source

Everything below is what you need. If you only want to use the program, the [binaries above](#install-a-ready-made-binary) are quicker.

### 1. What you need to install

| You need | Why | Windows | macOS | Linux |
|---|---|---|---|---|
| **Rust 1.74 or newer** (via `rustup`) | The compiler and `cargo` | [rustup-init.exe](https://rustup.rs) | `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \| sh` | same command as macOS |
| **A C linker** | Rust calls it to produce the executable | **Build Tools for Visual Studio** with the **Desktop development with C++** workload | `xcode-select --install` | `sudo apt install build-essential` (Debian/Ubuntu), `sudo dnf install gcc` (Fedora), `sudo pacman -S base-devel` (Arch) |
| **Git** (or download the ZIP from GitHub) | To fetch the code | [git-scm.com](https://git-scm.com/download/win) | `xcode-select --install` | `sudo apt install git` |
| **curl** *(only for free proxy lists)* | Downloads the lists (std has no TLS) | included in Windows 10 (1803+) and 11 | included | `sudo apt install curl` |
| **tor** *(only for `kind = "tor"`)* | The Tor program that toonel-rs starts | [Tor Expert Bundle](https://www.torproject.org/download/tor/) | `brew install tor` | `sudo apt install tor` (then `sudo systemctl disable --now tor` so the system service does not compete) |
| **OpenSSH client** *(only for `kind = "ssh"`)* | Opens the tunnel to your server | Settings, Optional features, **OpenSSH Client** | included | `sudo apt install openssh-client` |
| **Cloudflare WARP** *(optional)* | A free, stable exit | [Cloudflare WARP](https://one.one.one.one/) | same | same |

> [!IMPORTANT]
> **Windows: install the C++ build tools first.** The most common failure is
> `error: linker 'link.exe' not found`. Install *Build Tools for Visual Studio* from
> <https://visualstudio.microsoft.com/visual-cpp-build-tools/>, tick **Desktop development with C++**, finish the
> installer, then **close and reopen your terminal**. Visual Studio Code is not enough.
>
> **Linux: use rustup, not the distribution's `rustc` package**, which is often older than 1.74.

Check your tools:

```sh
rustc --version     # 1.74.0 or newer
cargo --version
git --version
```

### 2. Get the code, build, test

```sh
git clone https://github.com/nissay87/toonel-rs.git
cd toonel-rs

cargo build --release          # produces target/release/toonel-rs (toonel-rs.exe on Windows)
cargo test --release           # optional: 15 tests, needs no internet, tor or ssh
```

Without Git: download **Code, Download ZIP** from GitHub, extract it, and open a terminal in the extracted `toonel-rs-main` folder.

The first build takes under a minute because there are no dependencies to download.

### 3. Run it

```sh
# Windows PowerShell
copy config.example.toml toonel.toml
.\target\release\toonel-rs.exe check -c toonel.toml --wait 60
.\target\release\toonel-rs.exe run   -c toonel.toml

# macOS and Linux
cp config.example.toml toonel.toml
./target/release/toonel-rs check -c toonel.toml --wait 60
./target/release/toonel-rs run   -c toonel.toml
```

You can also build and run in one step: `cargo run --release -- run -c toonel.toml` (note the extra `--`).

To update later: `git pull` and `cargo build --release` again.

## Your first run, step by step

1. **Copy the example config** to `toonel.toml` (see above). The example enables two free proxy lists, so it can work with nothing else installed.
2. **Check which exits work:**
   ```text
   toonel-rs check -c toonel.toml --wait 60
   ```
   It starts everything, probes every upstream until all pass or the wait time ends, and prints a table with
   `OK` or `FAIL` and the reason. The exit code is 0 if at least one upstream works.
3. **Start the proxy:** `toonel-rs run -c toonel.toml`. Leave this window open.
4. **Open the status page:** <http://127.0.0.1:7999/>. Free proxy slots show their real address once a working one is found.
5. **Test it:**
   ```sh
   curl -x socks5h://127.0.0.1:1080 https://ifconfig.me          # fastest exit
   curl -x socks5h://us:x@127.0.0.1:1080 https://ifconfig.me     # exit in the US
   ```
   On Windows PowerShell use `curl.exe`, because `curl` is an alias for another command in Windows PowerShell 5.1.
   If the printed IP is not yours, the tunnel works.
6. **Stop** with Ctrl+C. Child processes (`tor`, `ssh`) are stopped too.

## Using the proxy

### Choosing a location per connection

The proxy **user name** is the location. The password is ignored (type anything).

| Client says | Result |
|---|---|
| no user name, or `auto`, `any`, `default` | Use the default location (from the config or the status page), else any location, best exit first |
| `de`, `DE`, `loc-de`, `country-de` | Only exits whose `location` is `DE` |
| a location that no upstream has | SOCKS5 reply `0x02` (not allowed) or HTTP `503`, with a message listing the available locations. There is no silent fallback to another country. |

### Applications

| Application | How to set the proxy |
|---|---|
| **curl** | `curl -x socks5h://de:x@127.0.0.1:1080 URL`. Use `socks5h` (not `socks5`) so the exit resolves DNS. For HTTP: `-x http://de:x@127.0.0.1:1080` |
| **Firefox** | Settings, Network Settings, Manual proxy, **SOCKS Host** `127.0.0.1` port `1080`, **SOCKS v5**, tick **Proxy DNS when using SOCKS v5** |
| **Chrome / Edge** | They use the system proxy. Easier: start with `--proxy-server="socks5://127.0.0.1:1080"` (Chrome sends DNS through SOCKS5 in this mode) |
| **Windows system proxy** | Settings, Network, Proxy, Manual: address `127.0.0.1`, port `1080` (this is used as an HTTP proxy; it cannot carry a location) |
| **git** | `git config --global http.proxy socks5h://127.0.0.1:1080` |
| **npm / pip** | `npm config set proxy http://127.0.0.1:1080` and `pip install --proxy http://127.0.0.1:1080 package` |
| **SSH** | `ssh -o ProxyCommand="nc -X 5 -x 127.0.0.1:1080 %h %p" user@host` |
| **Python requests** | `proxies={"https": "socks5h://de:x@127.0.0.1:1080"}` (needs `pip install requests[socks]`) |

### Port mappings

Forward a fixed local port to a fixed destination, going out through a location. This is Toonel's `local port;host;remote port` table:

```toml
[[map]]
local = 2222                       # or "127.0.0.1:2222"
target = "internal.example.net:22"
location = "DE"                    # optional
```

Then `ssh -p 2222 user@127.0.0.1` reaches `internal.example.net:22` through a German exit.

## Upstream types in depth

An **upstream** is one exit. Each has a `name`, a `location` label and a `kind`.

### `tor`: country-pinned Tor exit (trusted network, no server needed)

```toml
[[upstream]]
name = "tor-de"
kind = "tor"
location = "DE"        # two-letter country code, required
# bin = "C:\\tools\\tor\\tor.exe"   # if tor is not on your PATH
```

toonel-rs writes a private `torrc` into your temp folder and starts `tor` on a free local port with
`ExitNodes {de}` and `StrictNodes 1`. Tor needs a minute to bootstrap the first time. Countries with few exit relays
may fail to build circuits; try another country. Temporary data stays in `toonel-rs-<pid>-<name>` inside your temp folder and is safe to delete after you quit.

### `ssh`: a hop to a server you control (most reliable)

```toml
[[upstream]]
name = "vps-fra"
kind = "ssh"
location = "DE"
host = "tunnel@fra.vps.example.net"   # user@server, required
port = 22                              # optional
identity = "~/.ssh/id_ed25519"         # optional key file
# args = ["-J", "jump.example.net"]    # optional extra ssh arguments
```

Runs `ssh -N -D 127.0.0.1:<port>` with `ExitOnForwardFailure`, keep-alives every 15 s, `BatchMode=yes` (never asks for a
password: use keys) and `StrictHostKeyChecking=accept-new` (new hosts are remembered, changed keys are refused).
Restarted with back-off (2 s up to 60 s) if it dies.

### `socks5` and `http`: any existing proxy

```toml
[[upstream]]
name = "warp"
kind = "socks5"
location = "WARP"           # any label you like
addr = "127.0.0.1:40000"
# username = "me"           # optional authentication
# password = "secret"
```

`kind = "http"` uses `CONNECT` and supports Basic authentication. **Cloudflare WARP** (free, official): install the WARP
app, run `warp-cli mode proxy` then `warp-cli connect` (check Cloudflare's documentation if your version differs), and it
listens on `127.0.0.1:40000`.

### `[[source]]`: free public proxy lists (free, untrusted)

```toml
[[source]]
name = "free-us"
protocol = "socks5"          # socks5 or http
location = "US"              # label for every proxy in this list ("MIX" if countries are mixed)
url = "https://cdn.jsdelivr.net/gh/proxifly/free-proxy-list@main/proxies/countries/US/data.txt"
keep = 3                     # how many working proxies to hold at once
```

How it works:

1. Downloads the list with `curl` (or reads `file = "path"`).
2. Extracts `ip:port` entries. Lines may be `1.2.3.4:1080`, `socks5://1.2.3.4:1080`, or have extra columns. Entries with the wrong scheme (for example `socks4://`) and invalid addresses are skipped.
3. Shuffles, takes up to `max_candidates` (default 60), and tests them with 16 worker threads.
4. **Verification:** the proxy must open a tunnel to `verify_target` (default `1.1.1.1:80`), receive an HTTP answer, and the answer must contain `verify` (default `cloudflare`). Proxies that only pretend to connect, return junk, or hijack the page are rejected.
5. The fastest `keep` proxies fill the slots `<name>-1`, `<name>-2`, ... Dead ones are dropped and refilled (retry every 60 s while slots are empty).

> [!WARNING]
> Free proxies are operated by strangers. They can read and alter anything that is not protected by HTTPS, and a
> verified proxy can still be dishonest. Use them for casual browsing only. Never log in to accounts, enter payment
> details or send secrets through them. Expect that only a few work at any moment.

Only the US list URL above is a confirmed path. Other country lists on the same host follow the same pattern
(`.../countries/DE/data.txt`) but you should check each URL. If a URL is wrong, the log says `download failed`.
You can also save your own list (one `ip:port` per line) and use `file = "C:\\proxies\\nl.txt"`.

### `direct`

```toml
[[upstream]]
name = "direct"
kind = "direct"
```

No tunnel: connections leave from your own IP. Useful as a last-resort fallback, and it proves the proxy itself works.

### Which exit is chosen

For each connection the pool builds an ordered candidate list: healthy upstreams in your config (ordered by the strategy),
then healthy free-list proxies, then unhealthy ones as a last resort. It tries up to four candidates. A destination that
is unreachable (SOCKS5 reply "host unreachable", "connection refused", and similar) is reported to the client and does
**not** count against the upstream.

## Configuration reference

The file is a small subset of TOML: sections `[general]`, `[[upstream]]`, `[[source]]`, `[[map]]`; values that are strings
in double quotes, whole numbers, or one-line lists of strings; `#` comments. Unknown keys are errors, so typos are caught.
Default file name: `toonel.toml` in the current folder (change with `-c`).

### `[general]`

| Key | Default | Meaning |
|---|---|---|
| `listen` | `"127.0.0.1:1080"` | Address of the proxy (SOCKS5 and HTTP). Port `0` picks a free one |
| `web` | `"127.0.0.1:7999"` | Status page address. `"off"` disables it |
| `strategy` | `"fastest"` | `fastest`, `round-robin` or `failover` |
| `location` | none | Default location when the client does not ask for one |
| `health_interval` | `20` | Seconds between health probes (2 to 3600) |
| `health_target` | `"1.1.1.1:443"` | `host:port` that is probed **through** each upstream (TCP connect only) |
| `connect_timeout_ms` | `8000` | Timeout per connection attempt (500 to 120000) |
| `max_connections` | `1024` | Simultaneous client connections; extra ones are dropped |

### `[[upstream]]`

| Key | Used by | Meaning |
|---|---|---|
| `name` | all | Unique name (required) |
| `kind` | all | `direct`, `socks5`, `http`, `ssh`, `tor` (required) |
| `location` | all except `direct` | Location label, upper-cased. Required. For `tor`, a two-letter country code |
| `addr` | `socks5`, `http` | `host:port` of the proxy (required) |
| `username`, `password` | `socks5`, `http` | Credentials for the proxy |
| `host` | `ssh` | `user@server` (required) |
| `port` | `ssh` | SSH port |
| `identity` | `ssh` | Private key file |
| `bin` | `ssh`, `tor` | Path of the program if it is not on your PATH |
| `args` | `ssh`, `tor` | Extra command-line arguments, for example `["-J", "jump.example.net"]` |

### `[[source]]`

| Key | Default | Meaning |
|---|---|---|
| `name` | required | Unique name; slots are called `<name>-1` to `<name>-N` |
| `protocol` | `"socks5"` | `socks5` or `http` |
| `location` | required | Label for all proxies from this list |
| `url` or `file` | exactly one | Where to get the list |
| `keep` | `5` | Slots to fill (1 to 20) |
| `max_candidates` | `60` | How many listed proxies to test per refill (5 to 500) |
| `test_timeout_ms` | `5000` | Timeout per proxy test (500 to 30000) |
| `verify` | `"cloudflare"` | Text that must appear in the test answer. `""` only requires an HTTP answer |
| `verify_target` | `"1.1.1.1:80"` | `host:port` fetched through each candidate |

### `[[map]]`

| Key | Meaning |
|---|---|
| `local` | Port number or `host:port` to listen on (a bare number means `127.0.0.1:<port>`) |
| `target` | `host:port` to reach through the tunnel (required) |
| `location` | Optional location; otherwise any |

## Command line reference

```text
toonel-rs run     [-c config.toml] [-v]        start the proxy
toonel-rs check   [-c config.toml] [--wait N]  probe every upstream, print a table (default wait 45 s)
toonel-rs example                              print the commented example config
toonel-rs --version
```

| Option | Meaning |
|---|---|
| `-c FILE` | Config file (default `toonel.toml`) |
| `-v` or env `TOONEL_LOG=debug` | Debug log: every connection, every rejected proxy |
| `--wait N` | For `check`: maximum seconds to wait for slow starters such as Tor |

## The status page

`http://127.0.0.1:7999/` refreshes every five seconds and lists, for every upstream: name, **destination address**
(the proxy address of a free slot, your SSH host, the local port of a Tor child), location, kind, state
(`up`, `down`, `starting`, `empty`), latency, active and total connections, bytes up and down, and the last error.
The **Exit location** menu sets the default location immediately.

| Path | Meaning |
|---|---|
| `GET /` | The page |
| `GET /status.json` | The same data as JSON (`addr`, `state`, `latency_ms`, `free_public_proxy`, ...) |
| `POST /set` with `loc=DE` or `loc=auto` | Change the default location |

Requests whose `Host` header is not `localhost` or an IP address get `403` (DNS-rebinding protection), and `POST` requests from another origin get `403`.

## How it works

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/architecture-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/architecture-light.svg">
  <img alt="Architecture: your apps connect to the listener, the pool picks an upstream, the relay copies bytes" src="docs/assets/architecture-light.svg" width="100%">
</picture>

### Life of one connection

1. A client connects to the proxy port. The server peeks at the **first byte**: `0x05` means SOCKS5, anything else is parsed as an HTTP request.
2. **SOCKS5:** greeting, optional user/password (any credentials accepted, the user name becomes the location hint), then a `CONNECT` request with an IPv4, IPv6 or domain target. **HTTP:** `CONNECT host:port` (location hint from `Proxy-Authorization: Basic`), or `GET http://host/path` which is rewritten to origin form with `Connection: close`.
3. The pool filters upstreams by location, orders them by strategy, and tries up to four of them. Each attempt dials the upstream and speaks its protocol (SOCKS5 or HTTP `CONNECT` handshake, with the **domain name passed along unresolved**).
4. On success the client gets the success reply, then the **relay** runs two scoped threads copying bytes in each direction and counting them per upstream. When one side closes, the other direction is shut down cleanly.
5. On failure the client gets a SOCKS5 error code or an HTTP `502/503/504` with a plain explanation.

### Health and recovery

- One probe thread per upstream opens a real tunnel to `health_target` every `health_interval` seconds and keeps a smoothed latency (exponential average).
- One success marks an upstream **UP**. Two failures in a row mark it **DOWN**. Failures on real traffic count too.
- Managed upstreams (Tor, SSH) and free slots start DOWN and are probed every two seconds until the first success.
- A free-list slot whose proxy goes DOWN is emptied, and the source thread finds a replacement.

### Threads

| Thread | Count |
|---|---|
| Accept loop | one for the proxy, one for the web page, one per port mapping |
| Connection handler | one per client connection (512 KiB stack) plus one scoped copy thread while relaying |
| Health probe | one per upstream |
| Supervisor | one per `ssh` or `tor` upstream |
| Free-list source | one per `[[source]]`, plus up to 16 short-lived test workers |

### Shutdown

`SIGINT` and `SIGTERM` (Unix) or the console control handler (Windows) set a flag. The main thread calls `Handle::stop`, which
sets the stop flag, wakes the accept loops with a throw-away connection, kills `ssh` and `tor` children and joins every thread.

## Source code tour

About 2,300 lines of library and binary code, 400 lines of end-to-end tests, no dependencies.

```text
toonel-rs/
├── Cargo.toml              package metadata, release profile (LTO, stripped, panic = abort)
├── config.example.toml     the file printed by `toonel-rs example`
├── src/
│   ├── main.rs             command line, signal handling, the `check` command
│   ├── lib.rs              module list
│   ├── config.rs           TOML-subset parser and validation
│   ├── server.rs           listeners, accept loops, client handling, start/stop
│   ├── socks.rs            SOCKS5 client and server
│   ├── httpproxy.rs        HTTP proxy request parser and rewriter
│   ├── pool.rs             upstream state, selection, failover, health probes
│   ├── supervisor.rs       keeps ssh and tor children alive
│   ├── freelist.rs         free proxy lists: download, parse, verify, refill
│   ├── relay.rs            two-way byte copy with counters
│   ├── webui.rs            status page and JSON
│   └── util.rs             logging, base64, location parsing, byte formatting
├── tests/e2e.rs            end-to-end tests with fake SOCKS5 locations
├── docs/                   the website (GitHub Pages) and README images
└── .github/workflows/      CI and release builds
```

### `src/main.rs` (153 lines)

The entry point. Parses `run`, `check`, `example` and `--version`, loads the config and starts the server.
The `sig` module installs an interrupt handler without any crate: on Unix it declares libc's `signal` and registers
`SIGINT` (2) and `SIGTERM` (15); on Windows it calls `SetConsoleCtrlHandler`. Both only set an atomic flag, which the main loop polls
every 200 ms. `check` builds a `Pool` without listeners, starts supervisors and free-list threads, probes each upstream every two
seconds until all pass or the wait ends, then prints the table and returns exit code 0 if at least one works.

### `src/config.rs` (448 lines)

Types: `Config`, `General`, `UpstreamCfg`, `SourceCfg`, `MapCfg`, enums `Kind` and `Strategy`.
The parser is hand-written: `strip_comment` removes `#` comments outside quotes, `parse_string` handles escapes, `parse_value`
returns a `Value` (string, integer or list). Lines are grouped into `Table`s; each section reads its keys with `s`, `int`, `list`
and then `finish()` rejects any key left over. That is how unknown keys become errors with a line number.
Validation is per kind (for example a `tor` upstream needs a two-letter location). A `[[source]]` is expanded at parse time into
`keep` placeholder upstreams (`UpstreamCfg::blank`, `source = Some(name)`), which the pool later fills.

### `src/server.rs` (219 lines)

`start(cfg)` binds every listener first (so configuration errors appear before any child process starts), spawns supervisors, health
threads and free-list threads, then one accept loop per listener, and returns a `Handle` with the bound addresses (useful in tests
with port 0) and `stop()`. `accept_loop` enforces `max_connections` and spawns one small-stack thread per client.
`handle_proxy_client` sniffs the first byte, runs the SOCKS5 or HTTP path, asks the pool for a connection and calls `relay`.
`bind` prints a warning when a listener is not on loopback.

### `src/socks.rs` (262 lines)

Both halves of SOCKS5 (RFC 1928 and 1929), generic over `Read + Write` so they can be unit-tested with an in-memory stream.
`client_connect` performs greeting, optional user/password and `CONNECT`, always sending domain names unresolved. Its error type
`SocksError` separates `Target` (reply codes 3 to 6: the exit works, the destination does not) from `Refused` and `Upstream`
failures; the pool uses that to decide whether to penalise an upstream. `server_accept` negotiates with a local client and returns a
`Target { host, port, hint }`; `server_reply` sends the answer.

### `src/httpproxy.rs` (129 lines)

`read_request` reads up to 64 KiB of header, then returns a `Request`: `Connect` (with any bytes the client already sent after the
header), `Forward` (an absolute-URI request rewritten to origin form, dropping `Proxy-Authorization`, `Proxy-Connection`, `Connection`
and `Keep-Alive`, adding `Connection: close`) or `Local` (someone opened the proxy port in a browser). `Proxy-Authorization: Basic` is decoded only to read the user name.

### `src/pool.rs` (410 lines)

The core. `UpstreamRt` is the live state of one upstream: health flag, latency, failure count, connection and byte counters, the local port
of a managed child, and the address assigned to a free slot. `UpstreamRt::connect` is the single place that knows how to reach each kind
(direct dial, SOCKS5 handshake, HTTP `CONNECT`, or SOCKS5 to the local port of an `ssh` or `tor` child) and returns a `ConnError`
that is either `Upstream` (penalise) or `Target` (pass the error on). `Pool::candidates` filters by location, orders by strategy and puts
free slots after your own upstreams. `Pool::connect` walks the list. `probe` and `spawn_health` implement health checking with a smoothed latency.

### `src/supervisor.rs` (139 lines)

For each `ssh` or `tor` upstream, a thread picks a free local port, builds the command (`build_command` writes the `torrc` for Tor), spawns the child,
publishes the port on the upstream, watches stderr (kept for the last-error column) and waits for exit. On exit it clears the port, marks the upstream DOWN
and restarts after a back-off of 2 s doubling up to 60 s (reset after a child lived a minute). On stop it kills the child.

### `src/freelist.rs` (234 lines)

`parse_list` is deliberately tolerant. `fetch` shells out to `curl` (or reads a file). `validate` builds a temporary upstream for a candidate, opens a tunnel to `verify_target`, sends
`GET /` and checks the answer. `refill` releases dead slots, downloads, filters out proxies already in use, shuffles (a small xorshift seeded from the clock),
tests candidates on up to 16 scoped threads until enough pass, sorts by latency and assigns them. `spawn` runs one loop per source.

### `src/relay.rs` (49 lines)

`relay` uses `std::thread::scope` to run `pump` in both directions on shared `&TcpStream` references. A clean end-of-file shuts down only the write side of the peer (half-close);
an error shuts both sockets so the opposite direction unblocks. An `ActiveGuard` keeps the active-connection counter correct even on early exit.

### `src/webui.rs` (172 lines) and `src/util.rs` (95 lines)

`webui` serves the page, `status.json` and `POST /set`, with the Host and Origin checks described above. `util` holds the log macros (`info!`, `warn!`, `debug!`), a base64 decoder,
`norm_loc` (turns `loc-de`, `country-DE`, `auto` into a canonical location or none) and a byte formatter.

## Tests

```sh
cargo test --release
```

| Where | What it proves |
|---|---|
| `config.rs` | The example config parses; unknown keys and bad Tor locations are rejected; `[[map]]` shorthand and comments |
| `socks.rs` | Server parses a domain request and user-name hint; client sends a domain and maps "host unreachable" to a target error |
| `util.rs` | Base64 and location normalisation |
| `freelist.rs` | List parsing across many formats |
| `tests/e2e.rs` | Failover past a dead upstream, location chosen by SOCKS user name and by HTTP proxy auth, unknown location refused, plain HTTP forwarding, port mapping, status JSON, Host and Origin guards, **free list keeps only verified proxies** (a dead one and a lying one are rejected), **your upstream is preferred over a free proxy** |

The end-to-end tests start the real proxy and talk to fake SOCKS5 servers on localhost, so they need no internet, Tor or SSH.
Real network behaviour (live public lists, Tor, SSH, WARP) is not covered by automated tests: use `toonel-rs check`.

## Troubleshooting

Click an error to see the cause and the fix.

### Building from source

<details>
<summary><code>error: linker `link.exe` not found</code> (Windows)</summary>

Rust is installed but the Microsoft C++ linker is not. Install **Build Tools for Visual Studio**, tick **Desktop development with C++**
(with the MSVC compiler and a Windows SDK), finish, **close every terminal and open a new one**, then `cargo build --release` again.
Visual Studio Code alone does not include it. Alternative: install the GNU toolchain (`rustup toolchain install stable-x86_64-pc-windows-gnu`) with MSYS2/MinGW and build with `cargo +stable-x86_64-pc-windows-gnu build --release`.
</details>

<details>
<summary><code>'cargo' is not recognized</code> / <code>command not found: cargo</code></summary>

The terminal was opened before Rust was installed, or `~/.cargo/bin` (Windows: `%USERPROFILE%\.cargo\bin`) is not on your PATH. Close and reopen the terminal.
On macOS and Linux run `source "$HOME/.cargo/env"`.
</details>

<details>
<summary><code>error: linker `cc` not found</code> (Linux, macOS)</summary>

No C toolchain. Debian/Ubuntu: `sudo apt install build-essential`. Fedora: `sudo dnf install gcc`. macOS: `xcode-select --install`.
</details>

<details>
<summary><code>error: package `toonel-rs` requires rustc 1.74 or newer</code></summary>

Your Rust is too old, usually the one from the Linux package manager. Run `rustup update stable`, or install rustup from <https://rustup.rs>.
</details>

<details>
<summary><code>Could not resolve host: index.crates.io</code> or a download error during build</summary>

toonel-rs has no dependencies, so cargo should not download anything. If you see this, you are probably in the wrong folder (a different project)
or you modified `Cargo.toml`. Run the build in the folder that contains `Cargo.toml` and `src/`.
</details>

### Starting the program

<details>
<summary><code>error: cannot read toonel.toml: ...</code></summary>

The config file is not in the current folder. Use the full path: `-c C:\path\to\toonel.toml`. If the message ends with
`stream did not contain valid UTF-8`, the file was saved as UTF-16. This happens in Windows PowerShell 5.1 with `toonel-rs example > toonel.toml`.
Use `copy config.example.toml toonel.toml` instead, or save the file as **UTF-8** in your editor.
</details>

<details>
<summary><code>error: line 12: unknown key 'xyz' in [upstream]</code> and other <code>line N:</code> errors</summary>

The config has a typo or an unsupported key. The line number points at it. Keys are listed in the [configuration reference](#configuration-reference).
Other messages: `unknown section [x]` (only `general`, `upstream`, `source`, `map` exist), `key outside of any section`, `expected key = value`, `duplicate key`,
`unterminated string`. Strings need double quotes; on Windows write backslashes twice in paths: `"C:\\tools\\tor.exe"`.
</details>

<details>
<summary><code>error: no [[upstream]] defined</code></summary>

Every upstream and source in the file is commented out. Remove the leading `#` from at least one block, for example a `[[source]]` or the `direct` upstream.
</details>

<details>
<summary><code>error: cannot bind proxy on 127.0.0.1:1080: ... (os error 10048 / 98 / 48)</code></summary>

Another program, or a second copy of toonel-rs, already uses that port. Stop it, or change `listen` (and `web`) to other ports.
On Windows, `os error 10013` means the port is reserved by the system: pick a higher one such as `10800`.
</details>

<details>
<summary>Windows Defender Firewall or antivirus pops up, or flags the program</summary>

The firewall asks because the program listens on a port. Allow **private networks**; it only listens on loopback. The binaries are unsigned, so some antivirus tools and
SmartScreen warn about unknown programs. If that worries you, build from source and compare.
</details>

<details>
<summary>Linux: <code>Permission denied</code> or <code>GLIBC_2.xx not found</code></summary>

`chmod +x ./toonel-rs`. The release binary for Linux is statically linked and does not need a particular glibc. If you built it elsewhere and copied it to an older system, build there instead.
</details>

### Upstream problems

<details>
<summary><code>WARN 'tor-de': cannot start Tor process: No such file or directory (os error 2)</code></summary>

`tor` is not installed or not on your PATH. Install it (see the [requirements table](#1-what-you-need-to-install)) or set `bin = "C:\\path\\to\\tor.exe"` in that upstream. If you do not want Tor, delete the `tor` blocks.
</details>

<details>
<summary>Tor entries stay <code>starting</code> or <code>down</code></summary>

The first start can take one to two minutes. Run with `-v` to see Tor's log lines. If your network blocks Tor, it cannot connect at all. Some countries have too few exit relays for `StrictNodes`, so try another country code.
Make sure the system Tor service is not occupying the same files or ports (the program uses its own random ports).
</details>

<details>
<summary><code>'vps-fra': ...Permission denied (publickey)</code> or the SSH upstream never comes up</summary>

toonel-rs runs `ssh` with `BatchMode=yes`, so it cannot ask for a password. Test by hand first: `ssh user@host`. Use key authentication (`identity = "..."`), make sure the user may open TCP forwarding (`AllowTcpForwarding yes` on the server),
and that the host is reachable. `cannot start Ssh process` means the `ssh` program is missing (on Windows: Settings, Optional features, OpenSSH Client).
</details>

<details>
<summary><code>source 'free-us': download failed for URL: curl: (22) ... 404</code> / <code>403</code></summary>

`404`: the list URL does not exist (for example a country list that is not published). `403`: your network or a filter blocks that host. Open the URL in a browser to check it, try another list, or download a list yourself and use `file = "..."`.
</details>

<details>
<summary><code>cannot run curl (...)</code> or <code>curl: (60)</code> / <code>curl: (28)</code></summary>

`cannot run curl`: curl is not installed (it ships with Windows 10 1803 and later; on Linux `sudo apt install curl`). `(60)`: a certificate problem, often a company proxy that intercepts TLS: set the `HTTPS_PROXY` environment variable or use `file =`. `(28)`: timeout, check your connection.
</details>

<details>
<summary><code>none of N tested proxies worked (free proxies are often dead; will retry)</code></summary>

Normal for free lists: most entries are dead or slow, and a good share of working ones fail the verification on purpose. It retries every minute. Raise `max_candidates` and `test_timeout_ms`,
add a second list, or add a stable upstream (WARP, your own server).
</details>

<details>
<summary><code>no upstream for location 'DE' (available: MIX, US)</code></summary>

No upstream or source has `location = "DE"`. The message lists the locations that exist. Add one, or ask for an existing location. Locations are case-insensitive.
</details>

<details>
<summary><code>no working proxy for location 'US' yet (still searching / starting up)</code></summary>

The location exists but nothing there is ready: Tor is bootstrapping, SSH is connecting, or the free-list search has not found a working proxy yet. Watch the status page; try again in a minute.
</details>

<details>
<summary><code>all upstreams failed; last: 'x' [DE]: ...</code></summary>

Every candidate for that connection failed; the text after `last:` is the reason of the last one. Run `toonel-rs check`, read the status page's **Last error** column and run with `-v`.
</details>

<details>
<summary><code>toonel-rs check</code> shows every upstream as FAIL</summary>

Usually the machine has no internet, a firewall blocks outbound connections, or the `health_target` (default `1.1.1.1:443`) is blocked on your network. Set `health_target` to something reachable, for example `"example.com:443"`. A `direct` upstream is a quick test: if even that fails, the network is the problem.
</details>

### Using the proxy

<details>
<summary>The browser says "The proxy server is refusing connections"</summary>

toonel-rs is not running, or the port differs from the one configured in the browser. In Firefox choose **SOCKS v5** and tick **Proxy DNS when using SOCKS v5**. The proxy speaks SOCKS5 and HTTP, not SOCKS4.
</details>

<details>
<summary>My real IP or country still shows up</summary>

Check that you used `socks5h://` (not `socks5://`) in curl and similar tools, that the application really uses the proxy (many ignore the system setting), and compare with `curl -x socks5h://127.0.0.1:1080 https://ifconfig.me`. Browsers can also leak through WebRTC: disable it or use a browser profile with the proxy forced.
</details>

<details>
<summary>Certificate warnings on websites while using a proxy</summary>

Stop. A SOCKS5 tunnel cannot break HTTPS by itself, so a certificate warning means something between you and the site is tampering (typically a dishonest free proxy or a captive network). Do not click through. Remove free sources and use your own upstreams.
</details>

<details>
<summary>The status page says <code>bad Host header</code></summary>

The page only answers requests addressed to `localhost` or an IP address. Open <http://127.0.0.1:7999/> directly, not through a hostname or a reverse proxy.
</details>

<details>
<summary>After Ctrl+C a <code>tor</code> or <code>ssh</code> process is still running</summary>

Normally they are stopped. If the program was killed forcefully (Task Manager, `kill -9`), the children stay: end them with Task Manager or `pkill tor`.
</details>

<details>
<summary>WARP: <code>connection refused</code> to 127.0.0.1:40000</summary>

WARP is not running in proxy mode. Run `warp-cli mode proxy` and `warp-cli connect`, then `warp-cli status`. Another port can be set in WARP's settings: use the same one in `addr`.
</details>

If your problem is not here, [open an issue](https://github.com/nissay87/toonel-rs/issues/new/choose) with the output of `toonel-rs check` and `toonel-rs --version`.

## Security and limits

- **No authentication on the local proxy.** It binds to `127.0.0.1` by default. Changing `listen` to another interface exposes your tunnels to that network (the program warns you).
- **Free proxies are untrusted** (see above). Your own `tor`, `ssh` and WARP upstreams are always used first.
- **DNS** names are sent to the exit, not resolved on your computer, as long as the client uses SOCKS5 with remote DNS (`socks5h`, Firefox "Proxy DNS") or HTTP proxying.
- **Only TCP.** No UDP (no SOCKS5 `UDP ASSOCIATE`), so no QUIC/HTTP3 through the tunnel and no UDP-based apps. Browsers fall back to TCP.
- **No encryption on the local hop** between your application and toonel-rs (it is loopback). Encryption on the far hop depends on the exit: SSH and Tor encrypt, a free proxy does not.
- **IPv4 only** for entries in free lists. Upstream addresses of other kinds may be hostnames.
- **No hot reload.** Restart after editing the config.
- Tested on Linux by the author. Windows and Linux builds are produced and tested by CI on every push. The code should build on macOS from source, but that is not tested; reports are welcome.
- Use it lawfully and respect the rules of the networks and services you connect to.

See also [SECURITY.md](SECURITY.md).

## Roadmap ideas

These are ideas, not promises: SOCKS5 `UDP ASSOCIATE`, per-domain routing rules, config reload on file change, a tray icon, an optional password for the local proxy, SOCKS4 and `https://` upstreams, IPv6 list entries, signed Windows binaries, prebuilt macOS binaries.

## Contributing

Pull requests and issues are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md). The short version: keep it dependency-free, add a test, run `cargo test --release`.

## License

[MIT](LICENSE). Copyright (c) 2026 nissay87.
