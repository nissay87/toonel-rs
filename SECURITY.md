# Security

## Reporting a vulnerability

Please do not open a public issue for security problems. Use GitHub's private reporting:
**Security tab > Report a vulnerability** on this repository.
Include the version (`toonel-rs --version`), what you did, and what you saw.

## Things to know about the design

- The local proxy has **no authentication** and binds to `127.0.0.1` by default. If you change `listen` to a
  non-loopback address, anyone who can reach that port can use your tunnels. toonel-rs prints a warning in that case.
- The proxy's user name is only a **location hint**. The password is ignored.
- The status page rejects requests whose `Host` header is not an IP address or `localhost` (protection against DNS
  rebinding) and rejects cross-origin `POST` requests.
- **Free public proxies** (`[[source]]`) are run by strangers. They can read and change any traffic that is not
  protected by TLS. toonel-rs verifies that a proxy forwards traffic, not that its operator is honest.
- Config files can contain passwords for upstream proxies. `toonel.toml` is listed in `.gitignore`.
