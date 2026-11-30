# Productivity Suite

A desktop app that reads business email, sorts it, and drafts quote replies and
invoices from your own product, customer and price data. Nothing is sent until
you approve it.

Rust does the work. The UI is React in a Tauri 2 window. All data stays in one
SQLite file on the laptop. AI can run on a cloud provider, on your own AI machine
through any OpenAI compatible URL, or partly on the laptop.

Plan and system design: https://claude.ai/artifact/Acv2HoeD6CoYZsqfvK5NdT

## Status

Phases 0, 1 and 2 are in place. The app connects to one IMAP and SMTP account on
your own mail server, syncs the last 30 days of inbox mail, and keeps an IMAP
IDLE connection open so new mail shows up within seconds. An AI provider of
your choice (OpenAI, your own OpenAI compatible server, or Ollama) sorts each
message by type and urgency, writes a one line summary, and builds a morning
digest of what needs a reply. Mail HTML is sanitized and shown in a sandboxed
frame with remote content blocked. Nothing is ever sent by the app yet.

Phase 2 adds the business data. You keep customers, products, stock and
price rules (tiers, quantity breaks, category discounts, date ranges) in the
app. You can import them from Excel or CSV: the AI suggests which column holds
what from the headers and a few sample rows, you confirm, and Rust imports
every row. You can also point the app at folders of PDFs, Word files, sheets
and notes. It indexes them on the laptop and one search box finds products,
customers and passages in those files by keyword and by close spelling.

Next is phase 3: quote drafts from customer mail.

## Layout

| Path | What it holds |
| --- | --- |
| `crates/core` | Shared types: settings, business records, money and price rules, import mapping, errors. No I/O. |
| `crates/store` | SQLite access, migrations, settings storage, audit log, job queue and worker |
| `crates/vault` | Passwords and API keys in the OS keychain |
| `crates/mail` | IMAP sync and IDLE, SMTP login check, MIME parsing, HTML sanitizing |
| `crates/llm` | One chat interface over OpenAI, OpenAI compatible servers and Ollama |
| `crates/agent` | Mail triage, the daily digest, spreadsheet column mapping |
| `crates/index` | Spreadsheet reading, text extraction from files, folder indexing, hybrid search |
| `app/src-tauri` | Tauri shell. Opens the database, starts the workers and inbox watchers, exposes commands |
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
