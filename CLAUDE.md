# aka — URL shortener

## Commands
- Build: `cargo build --release`; static Linux binary: `cargo build-linux` (musl, rust-lld; alias in `.cargo/config.toml`)
- Run: `cargo run --release` (listens on 127.0.0.1:8080; plain HTTP, meant to run behind a TLS reverse proxy)
- Test: `cargo test`; lint: `cargo clippy --all-targets -- -D warnings`; format: `cargo fmt`
- Release: bump `version` in Cargo.toml, commit, tag `vX.Y.Z`, push, `sh scripts/package-release.sh`, then `gh release create vX.Y.Z dist/* --verify-tag --generate-notes` (see README)
- Hooks: `git config core.hooksPath .githooks` once per clone; the pre-commit hook blocks likely secrets (mark false positives with `allow-secret` on the line)

## Architecture
Single binary: hyper 1 (HTTP/1 only) on a current-thread tokio runtime inside a `LocalSet`, so shared state is `Rc`/`RefCell` (never hold a borrow across `.await`).
- `src/main.rs`: accept loop, connection cap (semaphore), header timeout, 16 KiB read buffer.
- `src/app.rs`: routing and handlers. `GET /` (app.html), `GET /last`, `POST /link` (body = URL), `GET /<ID>` (302), static files by name, `OPTIONS` (CORS preflight), 404 otherwise. Adds CORS/nosniff headers, strips HEAD bodies, writes the access log (client IP = rightmost `X-Forwarded-For` entry, trusted only from loopback peers).
- `src/store.rs`: bounded in-memory store (count and byte limits, oldest evicted first) and 5-char A-Z0-9 ids from the OS CSPRNG.
- `src/text.rs`: URL normalisation (WHATWG via `url`, output is ASCII), JSON escaping, ETags.
- `src/assets.rs`: files from `static/` embedded with `include_bytes!`; add new files to the `files!` list.
- `src/config.rs`: `AKA_*` environment variables and defaults.
- `src/tests.rs`: route-level tests through `App::handle`.
- `deploy/aka.service`: hardened systemd unit (DynamicUser, no capabilities, loopback-only IP allow-list); keep `systemd-analyze security` at "SAFE".

## Constraints
- After changing dependencies or files in `static/`, regenerate `THIRD-PARTY-LICENSES.txt` with `python3 scripts/third-party-licenses.py`; vendored files keep a one-line `/*! ... */` licence header and their full text in `LICENSES/`.
- Dependencies must stay pure Rust (cross-compiles from any OS); no web framework, no serde.
- Data structures must stay bounded; responses never include stack traces or server paths.
- Never commit hostnames, server paths, emails or credentials; use placeholders (e.g. `s.example.com`) and environment variables.
