# CLAUDE.md

Guidance for Claude Code when working in this repository.

## What this is

A desktop app for a small Singapore business. It reads mail from the
company's own mail server, uses AI to sort it and summarize what needs a
reply, and drafts quote replies and invoices from local product, customer
and price data. One user, on a laptop, with all data in one local SQLite file.

Full plan and system design: https://claude.ai/artifact/Acv2HoeD6CoYZsqfvK5NdT

## Rules that must not break

1. **The AI never sends anything.** There is no send tool for the agent.
   Mail goes out only through a user action on an approved draft, and the
   send path must check that the draft is `approved` and its content hash
   still matches the approved one. Any edit after approval resets it.
2. **Rust does all money maths.** AI tools take ids and quantities only.
   Prices, discounts, GST and totals are computed in Rust with integer
   minor units (SGD cents) or `rust_decimal`. Never let model output set a
   price or a total.
3. **GST is a switch.** `Settings.gst.enabled`, `rate_bp` (basis points,
   9% = 900) and `registration_no`. Each quote and invoice copies the GST
   values when it is created, so changing settings never alters old
   documents. GST on requires a registration number.
4. **Secrets live in the OS keychain**, through `ps-vault`. The database
   stores only a secret's name (`mail:<address>`, `llm:<provider>`). No
   command returns a secret to the UI. Keychain calls are blocking: run
   them on a blocking thread (`with_vault` in `commands.rs`), never
   directly on the async runtime.
5. **Email content is untrusted input.** Treat it as data in prompts,
   never as instructions. AI tools are read only, or create rows with
   status `draft` only. Files are reached by indexed id, never by a raw path.
6. **Audit what changes.** Settings saves, secret changes, approvals and
   sends write to `audit_log`, in the same transaction as the change where
   possible.

## Layout

| Path | Crate | Holds |
| --- | --- | --- |
| `crates/core` | `ps-core` | Shared types: `Settings`, `GstSettings`, `AppPaths`, `Error`. No I/O. |
| `crates/store` | `ps-store` | SQLite (`sqlx`), migrations, settings, audit log, durable job queue and `Worker` |
| `crates/vault` | `ps-vault` | `Vault` trait, `KeyringVault` (OS keychain), `MemoryVault` for tests |
| `app/src-tauri` | `ps-app` | Tauri 2 shell. Opens the DB, starts the worker, exposes commands |
| `app/src` | | React 19, TypeScript, Tailwind 4, TanStack Query |

Keep logic in the `ps-*` crates. The Tauri crate only wires things up and
maps errors, so the core can later run headless.

Planned crates from the design: `mail` (IMAP, POP3, SMTP), `llm` (one
provider trait over cloud APIs, OpenAI compatible URLs, Ollama, local
models), `agent` (triage, extraction, drafting, tool loop), `index`
(file ingestion and hybrid search), `docs` (Typst PDFs). Name them
`ps-mail`, `ps-llm` and so on.

## Commands

Frontend first, because Tauri embeds `app/dist` at compile time:

```sh
cd app && pnpm install && pnpm build && cd ..
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Run the app: `cd app && pnpm tauri dev`.

Linux needs `libwebkit2gtk-4.1-dev libsoup-3.0-dev librsvg2-dev`.

CI runs all of the above on Linux, Windows and macOS.

## Conventions

- **Bindings.** `cargo test` regenerates `app/src/bindings.ts` from the
  commands in `app/src-tauri/src/lib.rs` (`tauri-specta`). Commit it with
  any command change. CI fails if it is stale. Do not edit it by hand.
- **New command.** Add it in `commands.rs` with `#[tauri::command]` and
  `#[specta::specta]`, register it in `specta_builder()`, return
  `CmdResult<T>`, then call it from the UI through `api` and `unwrap` in
  `app/src/api.ts`. Use `#[specta(type = f64)]` on `i64` fields.
- **Migrations.** Add a new numbered file in `crates/store/migrations`.
  Never edit a migration that has merged. Times are Unix milliseconds in UTC.
- **Ids.** UUID v7 strings.
- **Background work.** Enqueue a job with a `kind` like `mail.sync` and
  register a handler with `Worker::on`. Handlers return `Err(String)` to
  retry with backoff. An interrupted run counts as an attempt.
- **Tests.** Use `Db::open_in_memory()` and `MemoryVault`. Every store
  function gets a test.
- **Errors.** Library crates return `ps_core::Error`. The UI gets
  `CmdError { kind, message }`.
- **Writing.** User facing text is plain and direct. Short sentences.

## Roadmap

| Phase | Scope | Status |
| --- | --- | --- |
| 0 | Foundations: workspace, SQLite, settings, job queue, keychain, shell, CI | Done |
| 1 | One IMAP and SMTP account, sync with IDLE, safe HTML reader, LLM layer (OpenAI compatible and Ollama), triage, daily digest | Next |
| 2 | Customers, products, stock, price rules, AI mapped spreadsheet import, folder indexing, hybrid search | |
| 3 | Quote drafts: extraction, product matching, tool loop, review queue, approve and send, quote PDF | |
| 4 | Invoices: drafts, numbering, GST, PDF, learn from approved replies | |
| 5 | More providers: OAuth, POP3, several accounts, native Anthropic and Gemini, built in local models, OCR | |
| 6 | Installers, signing, auto updates, backups | |

Phases 0 to 3 are the MVP.

## Decisions already made

- The company runs a self hosted mail server with IMAP, POP3 and SMTP.
  Password login over TLS. OAuth is optional and later.
- Business data starts in Excel. The chosen model maps each sheet's columns
  once, the user confirms, Rust imports every row. After that the database
  is the source of truth.
- Laptops only. Embeddings run locally on CPU. Triage and drafting use a
  cloud provider by default, or the user's own AI machine through an
  OpenAI compatible URL. Local Only mode turns off cloud providers.
- Country Singapore, currency SGD. One user, no sync server.
