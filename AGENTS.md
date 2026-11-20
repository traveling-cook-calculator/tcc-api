# AGENTS.md

Guidance for AI coding agents (VS Code Copilot, Cline, Cursor, etc.) using
DeepSeek in this repository.

## Golden rules

1. This is a Rust workspace that is built with Cargo. Always build/test after
   code changes before reporting them as done.
2. Do not edit generated files (e.g. `Cargo.lock`, `target/`) or SQL
   migrations unless the task explicitly requires it.
3. Preserve the clean architecture:

   `src/api` -> `src/application` -> `src/domain` -> `src/infrastructure`

   Do not introduce reverse dependencies.
4. Prefer existing patterns and helper functions over inventing new ones.
5. Run `cargo fmt --all` after every Rust edit before finishing a task.
6. The code uses `sqlx` (not Diesel) and the layout below.
7. **Personal data never goes into logs, spans or metrics.** Every
   `#[tracing::instrument]` must skip request bodies, claims, tokens, mail
   addresses, phones, addresses (`skip(payload, ...)`); `src/log_safety_tests.rs`
   fails the build otherwise. Metric attributes have a small fixed set of values
   (never ids or names).
8. **Every new table or column with personal data needs a retention rule**
   (`src/application/retention.rs`, `docs/DATENSCHUTZ.md`) and must be part of
   `GET /me/export` and the erase paths. Add a DB test for it.
9. **Every new route must be documented in `openapi/swagger.yml`** with its
   `security`; `tests/api/security` checks that bearer-only routes refuse
   requests without a token.
10. Read configuration only in `src/config.rs` (strict in production), not with
    `std::env::var` in handlers.

## How to use the VS Code tools

The workspace defines reusable tasks in `.vscode/tasks.json`.
Prefer them over raw shell commands so results are standardized and captured
by VS Code (menu: **Terminal → Run Task…**).

| VS Code task           | Exact equivalent command                                             | Purpose                       |
| ---------------------- | -------------------------------------------------------------------- | ----------------------------- |
| `rust: build`          | `cargo build`                                                        | Debug build                   |
| `rust: check`          | `cargo check`                                                        | Fast type/borrow check        |
| `rust: test`           | `cargo test`                                                         | Run all tests                 |
| `rust: test api`       | `cargo test --test api`                                              | Run API integration tests     |
| `rust: format check`   | `cargo fmt --all -- --check`                                         | Verify formatting (read-only) |
| `rust: clippy`         | `cargo clippy -- -D warnings`                                        | Lint, deny warnings           |
| `rust: run`            | `cargo run`                                                          | Start the API (port 3000)     |
| `infra: postgres up`   | `docker compose -f tests/infra/docker-compose.yaml up -d --wait`     | Start test infrastructure     |
| `infra: postgres down` | `docker compose -f tests/infra/docker-compose.yaml down`             | Stop test infrastructure      |

If a VS Code task cannot be used (for example in a non-VS Code environment),
use the exact equivalent command from the table.

## Commands

- Format code before finishing Rust work:
  `cargo fmt --all`
- Lint with warnings denied:
  `cargo clippy --all-targets --all-features -- -D warnings`
- Build:
  `cargo build`
- Run all tests:
  `cargo test`
- Run only the API integration test suite:
  `cargo test --test api -- --nocapture`
- Start the server:
  `cargo run`
  - Listens on `http://localhost:3000`
  - Health endpoint: `GET /health`
- Database migrations are plain SQL files in `migrations/` and are managed by
  `sqlx` (not Diesel). Do not create Diesel-style migration folders.

## Project layout

```
src/
  main.rs                   # Wiring: config, telemetry, middleware stack, shutdown
  config.rs                 # Environment configuration (strict in production)
  telemetry/                # Logs/traces/metrics (OTLP), HTTP middleware, metrics
  jobs.rs                   # Background jobs (retention, image GC) with locking + metrics
  rate_limit.rs             # Client IP behind proxies
  error.rs                  # AppError + error mapping
  api/                      # HTTP layer: handlers, DTOs, auth, routes
  application/              # Business logic / orchestration
    mail/                   # Mail worker, template engine, context building
    retention.rs, account.rs # Data deletion, export/erasure of the account
  domain/                   # Domain types
  infrastructure/           # DB (sqlx), external integrations
docs/                       # DATENSCHUTZ, OBSERVABILITY, PRODUCTION_READINESS
migrations/                 # sqlx SQL migrations (*.up.sql / *.down.sql)
tests/api/                  # Integration tests, entry point: tests/api/mod.rs
email_templates/            # Email body/subject templates
openapi/swagger.yml         # OpenAPI 3.0 specification
```

## Integration test notes

- Test infrastructure is started with the `docker compose` command above.
- The test binary is defined in `Cargo.toml` as `name = "api"` with path
  `tests/api/mod.rs`.
- Unit and DB tests: `DATABASE_URL=postgresql://postgres:password123@localhost:5432/tcc_db cargo test --bin tcc_api -- --include-ignored`
  (DB tests are `#[ignore]`d without a database).
- Tests require a running API instance and PostgreSQL. In CI, environment
  variables such as `DATABASE_URL`, `SMTP_HOST`, `EMAIL_TEMPLATES_DIR`,
  `TEAM_DEEPLINK_BASE_URL`, and `ADMIN_TEAM_LINK_BASE_URL` are set explicitly;
  mirror these when running tests locally.
- To debug tests, prefer:
  `cargo test --test api -- --nocapture`

## Style and conventions

- Rust edition 2024 (see `Cargo.toml`).
- Errors are centralized via `src/error.rs` (`thiserror` + `anyhow`).
- Request/response DTOs live in `src/api/models.rs` and are validated with the
  `validator` crate.
- Authentication uses JWT (`jsonwebtoken`) against Keycloak; the signing keys
  are refreshed in the background and on an unknown key id.
- Format with `cargo fmt`, lint with `cargo clippy`. Match surrounding code
  conventions instead of introducing different formatting or error handling.