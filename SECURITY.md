# Security policy

Lesslands is built security-first, so reports are welcome and handled with priority.

## Reporting a vulnerability

Use GitHub's private vulnerability reporting: **Security → Report a vulnerability** on this repository. Do not open a public issue, pull request or discussion.

Include the affected version or commit, the steps or packets to reproduce, and the impact you observed (crash, memory growth, CPU exhaustion, bypass of a check, data access).

## What counts

- Any way for a remote client, before or after login, to crash the server, stall a tick, or make memory or CPU grow without bound.
- Any bypass of server authority (movement, inventory, combat, block changes) or of the built-in anti-cheat checks.
- Any way for a plugin to escape its sandbox or its CPU and memory limits.
- Any access to the web panel without valid credentials.
- A malicious world file, resource pack or plugin package that causes the above.

## Supported versions

Until 1.0, only the latest release and `main` receive fixes.
