# Productivity Suite

A desktop app that reads business email, sorts it, and drafts quote replies and
invoices from your own product, customer and price data. Nothing is sent until
you approve it.

Rust does the work. The UI is React in a Tauri 2 window. All data stays in one
SQLite file on the laptop. AI can run on a cloud provider, on your own AI machine
through any OpenAI compatible URL, or partly on the laptop.

Plan and system design: https://claude.ai/artifact/Acv2HoeD6CoYZsqfvK5NdT

## Status

Phase 0 (foundations) is in place: the workspace, database with migrations,
settings with the GST switch, a durable background job queue, OS keychain
storage for secrets, logging, the app shell and CI. Mail and AI arrive in
phase 1.

## Layout

| Path | What it holds |
| --- | --- |
| `crates/core` | Shared types: settings, app folder layout, errors. No I/O. |
| `crates/store` | SQLite access, migrations, settings storage, audit log, job queue and worker |
| `crates/vault` | Passwords and API keys in the OS keychain |
| `app/src-tauri` | Tauri shell. Opens the database, starts the worker, exposes commands |
| `app/src` | React UI. `bindings.ts` is generated from the Rust commands |

## Setup

You need Rust (stable), Node 22 and pnpm 10. On Linux also install the Tauri
system packages:

```sh
sudo apt-get install libwebkit2gtk-4.1-dev libsoup-3.0-dev librsvg2-dev
```

Run the app in development mode:

```sh
cd app
pnpm install
pnpm tauri dev
```

Run the checks CI runs:

```sh
cd app && pnpm build && cd ..
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

`cargo test` also regenerates `app/src/bindings.ts`. Commit it whenever you
add or change a command.

## Where the app keeps data

The app data folder is chosen by the OS, for example
`%APPDATA%\com.productivitysuite.desktop` on Windows or
`~/Library/Application Support/com.productivitysuite.desktop` on macOS. It holds
`app.db`, a `logs` folder, and folders for raw mail, documents and prompt
templates. The System page in the app shows the exact path.

Secrets never go into the database. They live in the OS keychain under the
service name `com.productivitysuite.desktop`.
