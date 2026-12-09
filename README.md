# Traveling Cook Calculator API

REST API for organising "Cook & Run" events (progressive dinners): organisers
create a project, teams register through a link, the planner distributes them
over the courses, and everybody receives their route. Built with **Rust**,
**axum**, **sqlx** and **PostgreSQL**; authentication through **Keycloak**.

## Documentation

| Document | Content |
|---|---|
| [docs/PRODUCTION_READINESS.md](docs/PRODUCTION_READINESS.md) | configuration, hardening, go-live checklist, known limitations |
| [docs/DATENSCHUTZ.md](docs/DATENSCHUTZ.md) | GDPR: data inventory, roles, retention/deletion concept, data subject rights (German) |
| [docs/OBSERVABILITY.md](docs/OBSERVABILITY.md) | logs, metrics, traces: conventions, metric list, alerts (German) |
| [openapi/swagger.yml](openapi/swagger.yml) | the API contract |
| [AGENTS.md](AGENTS.md) | rules for coding agents / contributors |

## Features

- **Teams and registration** through a public link, self-service for participants
  with a secret token (view, edit, cancel, confirm the email with the secret of the mail link), notes and audit log for organisers
- **Courses, plan, route mails**, schedule designs ("Laufzettel") with images
- **Mail outbox + worker**: mails are queued in the request transaction and sent
  by a background worker with retry and backoff
- **Privacy by design**: automatic deletion after the event (retention job),
  data export and erasure for the organiser account, no personal data in logs
- **Observability**: logs, traces and metrics over one OpenTelemetry pipeline
- **Hardened for the internet**: strict production configuration, rate limiting
  that works behind proxies, security headers, key rotation, graceful shutdown

## Quick start (development)

Requirements: Rust (edition 2024, current stable), Docker.

```bash
cp .env.example .env
docker compose -f tests/infra/docker-compose.yaml up -d --wait   # Postgres, Keycloak, Mailpit, Grafana stack
cargo run                                                          # http://localhost:3000, migrations run at startup
curl localhost:3000/health
```

Mailpit (caught mails): <http://localhost:8025>, Grafana: <http://localhost:5000>,
Prometheus: <http://localhost:9090>.

## Configuration

Everything comes from environment variables, read once in `src/config.rs`.
`APP_ENV=development` (default for `cargo run`) uses development defaults.
`APP_ENV=production` (**default in the Docker image**) refuses to start unless
database, auth server, CORS origins and mail are configured explicitly and
rejects unsafe values (http URLs, `*` as origin, `DISABLE_RATE_LIMIT`,
unencrypted SMTP). The complete table is in
[docs/PRODUCTION_READINESS.md](docs/PRODUCTION_READINESS.md#1-konfiguration).

## Development

```bash
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo build

# unit tests + database tests (need a PostgreSQL; a database is created per test)
DATABASE_URL=postgresql://postgres:password123@localhost:5432/tcc_db \
  cargo test --bin tcc_api -- --include-ignored

# integration tests against a running API (needs the compose stack, see AGENTS.md).
# Start the API with DISABLE_RATE_LIMIT=true, otherwise the per-IP limiter answers 429.
# The suite deletes the projects of its test users (alice, bob) once at the start,
# because a user may own at most 255 projects and the tests never clean up.
cargo test --test api -- --nocapture
```

Migrations are plain SQL files in `migrations/` (`*.up.sql` / `*.down.sql`),
applied by sqlx at startup (guarded by an advisory lock, safe with several pods).
All earlier migrations were merged into `20261127_initial` when the server was set up anew; add new
migrations next to it from now on.

### Project structure

```
src/
  main.rs            wiring: config, telemetry, middleware stack, graceful shutdown
  config.rs          environment configuration (strict in production)
  telemetry/         OTLP logs/traces/metrics, request middleware, metric definitions
  jobs.rs            background jobs (retention, image GC): scheduling, locking, metrics
  rate_limit.rs      client IP behind reverse proxies
  api/               HTTP: routes, DTOs, auth (Keycloak JWT), validation
  application/       business logic (team, project, plan, retention, account, mail/)
  domain/            domain types
  infrastructure/    PostgreSQL (sqlx)
email_templates/     mail templates (subject, html, txt)
migrations/          SQL migrations
openapi/             API specification
docs/                operations, privacy, observability
tests/api/           integration tests, tests/infra: local infrastructure
```

Dependencies point one way: `api → application → domain → infrastructure`.

## API overview

See [openapi/swagger.yml](openapi/swagger.yml) for the contract. In short:

- **Organiser** (Keycloak bearer token, permission `user`): `/project...`
  (projects, courses, teams, notes, share config, plan, designs),
  `GET /me/export`, `DELETE /me?confirm=true`
- **Participant** (secret token in header `x-access-token`, no login):
  `POST /project/{p}/team/{t}` (register), `GET/PATCH` the own team,
  `.../verify`, `.../cancel`, `.../plan`, `.../design`
- **Operations**: `GET /health/live`, `GET /health/ready`

Errors are `{"error": "..."}` with the usual status codes; internal details are
never returned. Every response carries `X-Request-Id`; `429` carries
`Retry-After`.

## CI/CD

`.github/workflows/ci-cd.yml`: format, clippy, `cargo audit`, unit and
integration tests (Keycloak, Mailpit and Postgres from the compose file),
binaries, container image with SBOM, signature and provenance. Renovate
([renovate.json](renovate.json)) merges minor/patch updates automatically after
seven days; major updates and security-relevant crates need a review.

## License

See [LICENSE](LICENSE).
