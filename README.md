# AKA //

A small, self-hosted URL shortener. Paste an http(s) URL, get a 5-character
short link and a QR code. It is a single static binary with its web page
embedded, using about 1-2 MB of RAM on Linux.

Links are kept in memory only: they are lost on restart, and when the
configured limits are reached the oldest links are dropped first.

aka speaks plain HTTP and is meant to run on loopback behind a TLS reverse
proxy (nginx, Caddy, HAProxy, ...).

## Build

Requires a Rust toolchain ([rustup](https://rustup.rs)).

```sh
cargo build --release          # native binary: target/release/aka
```

Static Linux binary (x86_64, musl), from any OS:

```sh
rustup target add x86_64-unknown-linux-musl   # once
cargo build-linux              # target/x86_64-unknown-linux-musl/release/aka
```

`build-linux` is a Cargo alias defined in `.cargo/config.toml`. It links with
`rust-lld`, which ships with rustup, so no C toolchain is needed.

Tests and lints:

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

## Run locally

```sh
cargo run --release
```

Then open <http://127.0.0.1:8080>. Settings come from environment variables,
for example `AKA_LISTEN=127.0.0.1:9000 cargo run --release`.

## Configuration

| Variable | Default | Meaning |
|---|---|---|
| `AKA_LISTEN` | `127.0.0.1:8080` | Address and port to listen on. |
| `AKA_BASE_URL` | *(unset)* | Public base of short links, e.g. `https://s.example.com`. If unset, links are built from the request's `Host` header with `http://`, so set it in production. |
| `AKA_MAX_LINKS` | `10000` | Maximum number of stored links. |
| `AKA_MAX_STORE_BYTES` | `8388608` | Maximum total size of stored target URLs (8 MiB). |
| `AKA_MAX_URL_BYTES` | `8192` | Maximum size of a submitted URL; larger requests get 413. |
| `AKA_MAX_CONNECTIONS` | `256` | Maximum simultaneous connections. |
| `AKA_TIMEOUT_SECS` | `10` | Timeout for receiving request headers and bodies, and for idle keep-alive connections. |

Invalid values stop the program with an error message.

## HTTP API

| Request | Response |
|---|---|
| `POST /link` with the URL as the body | `200 {"success":true,"message":"<short link>","link":"<short link>"}`, or `400`/`413` `{"success":false,"message":"..."}` |
| `GET /last` | `{"url":"<target>","aka":"<short link>"}` for the most recent link, or `{}` |
| `GET /<ID>` | `302` redirect to the target, or the 404 page |
| `GET /` | the web page |

Submitted URLs are normalised (WHATWG URL rules): international domain names
become punycode and other non-ASCII characters are percent-encoded.

## Run as a systemd service

```sh
cargo build-linux
sudo install -m 0755 target/x86_64-unknown-linux-musl/release/aka /usr/local/bin/aka
sudo install -m 0644 deploy/aka.service /etc/systemd/system/aka.service
sudo systemctl edit aka.service
```

In the editor, set at least your public URL:

```ini
[Service]
Environment=AKA_BASE_URL=https://s.example.com
```

Then start it and follow the log:

```sh
sudo systemctl enable --now aka.service
journalctl -u aka.service -f
```

The unit runs aka as a throwaway user with no capabilities, a read-only
system, a system-call filter, and network access limited to loopback.
`systemd-analyze security aka.service` rates it 0.9 ("SAFE"). If your proxy runs
on another host, change `AKA_LISTEN` and `IPAddressAllow=` in an override.

### Reverse proxy

Point the proxy at `http://127.0.0.1:8080` and have it add the client address
to `X-Forwarded-For`. aka logs the rightmost `X-Forwarded-For` entry for
requests coming from loopback, and the connection address otherwise. Example
for nginx:

```nginx
location / {
    proxy_pass http://127.0.0.1:8080;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
}
```

## Logging

One line per request on stdout (the journal under systemd), plus one line for
each link created:

```text
203.0.113.7 - POST /link HTTP/1.1 200 93 - 0.031 ms
Link created: https://s.example.com/K3Q9Z
```

## Licence

aka is released under the [MIT licence](LICENSE).

Third-party files embedded in the binary from `static/` (full texts in
[`LICENSES/`](LICENSES)):

- [Simple.css](https://simplecss.org) 2.3.7 (`simple.min.css`), MIT licence
- [QRCode.js](https://github.com/davidshimjs/qrcodejs) (`qrcode.min.js`), MIT licence;
  QR code algorithm by Kazuhiko Arase, MIT licence. "QR Code" is a registered
  trademark of DENSO WAVE INCORPORATED.
- [Exo 2](https://github.com/NDISCOVER/Exo-2.0) SemiBold (`Exo2-SemiBold.woff2`,
  Latin subset), SIL Open Font License 1.1

The binaries also include Rust crates under MIT, Apache-2.0, Zlib and
Unicode-3.0 licences. [`THIRD-PARTY-LICENSES.txt`](THIRD-PARTY-LICENSES.txt)
lists them with their licence texts; regenerate it with
`python3 scripts/third-party-licenses.py` after changing dependencies.
