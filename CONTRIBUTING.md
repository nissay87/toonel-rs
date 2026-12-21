# Contributing

Thanks for helping. The project has no third-party dependencies on purpose, so please keep it that way unless there
is a strong reason (TLS is the usual one).

## Set up

```sh
git clone https://github.com/nissay87/toonel-rs.git
cd toonel-rs
cargo test --release      # runs unit tests and the end-to-end tests
```

The end-to-end tests in `tests/e2e.rs` start the real proxy on localhost and talk to fake SOCKS5 "locations", so they
need no internet and no `tor` or `ssh`.

## Before you open a pull request

1. `cargo test --release` passes.
2. `cargo clippy --release` shows no new warnings.
3. New behaviour has a test. If it touches the network path, add or extend an end-to-end test.
4. If you add a config key, update `README.md` (configuration reference) and `config.example.toml`.

## Code map

See the "Source code tour" section of the README.
