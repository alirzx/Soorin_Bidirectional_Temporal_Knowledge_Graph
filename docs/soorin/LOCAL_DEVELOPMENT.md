# Local development

[Unified TKG Access V1](UNIFIED_TKG_ACCESS_V1.md) documents scoped graph readers and the SOC Gateway.

> Canonical local source builds use [Source deployment](SOURCE_DEPLOYMENT.md). The older Makefile/QA examples below are compatibility procedures for explicitly disposable labs only, not current Server 55 operations.

For local and Server 55 source builds, use the [isolated source deployment procedure](SOURCE_DEPLOYMENT.md).

## Native application and browser

Use PostgreSQL 16 with the pgvector extension installed on that server, Rust stable with Cargo, Python 3.11+, Poppler tools (including `pdftotext`), Node 20+ and pnpm 10.2.1. A local PostgreSQL service makes this a fully native setup. PostgreSQL in a loopback-only container makes it a hybrid setup. The canonical Compose deployment exposes only the application on the host. A native app needs its own reachable database address.

For a new local database, provision a migration owner, an empty database owned by that role, the `vector` extension, and a distinct login named `utopia_app` with CONNECT. Migration 0010 grants runtime privileges. Use a second, disposable database for automated tests. Keep passwords URL-encoded and provide the two PostgreSQL URLs through a private shell environment. Use the same database, data directory and signing/encryption keys for every preserve-mode restart.

From the checkout, build both application components:

```bash
repo=$(pwd -P)
(cd web && corepack pnpm install --frozen-lockfile && corepack pnpm build)
cargo build --locked -p utopia-server
python3 -m unittest discover -s soorin/tests -t .
```

Set `UTOPIA_DATABASE_URL` to the runtime login and `UTOPIA_MIGRATION_URL` to the owner login. Both URLs must identify the same dedicated database. Supply an absolute private directory in `TKG_LOCAL_STATE`. The app creates its key file on first start unless a persistent key is provided explicitly. The curated adapter starts `python3` from PATH and imports the checkout specified by `UTOPIA_SOC_PYTHON_ROOT`. Start from the isolated state directory so repository configuration does not select another service.

```bash
: "${TKG_LOCAL_STATE:?absolute directory for this local instance}"
: "${UTOPIA_DATABASE_URL:?runtime database URL}"
: "${UTOPIA_MIGRATION_URL:?migration database URL}"
umask 077
mkdir -p "$TKG_LOCAL_STATE/data"
target=$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
export UTOPIA_DATABASE_URL UTOPIA_MIGRATION_URL
export UTOPIA_BIND_ADDR=127.0.0.1:35216 UTOPIA_COOKIE_SECURE=false
export UTOPIA_WEB_DIST="$repo/web/dist" UTOPIA_DATA_DIR="$TKG_LOCAL_STATE/data"
export UTOPIA_SOC_PYTHON_ROOT="$repo"
(cd "$TKG_LOCAL_STATE" && exec "$target/debug/utopia-server")
```

Open `http://127.0.0.1:35216` and check `/api/v1/health`. Register the first local account, select its workspace, create restricted KBs and bind each Statements source independently. The server applies its embedded migration ledger on startup. Model workers are optional for curated ingestion, lexical search and graph reads. For model-backed retrieval, use the isolated workers and configure their endpoints and model IDs in workspace settings. Keep any host diagnostics on loopback. The first release rehearsal used host-native Rust, Python and browser assets with PostgreSQL 16 in Docker. Its native app port was 35216 and its disposable database port was 35432.

## Historical container labs

Repository: `/mnt/X/Soorin/soorin_bi_TKG/utopia`; active branch: `main`. Preserve existing services and volumes.
Both the historical 1516/1517 lab and the 2516/2517 source-build project may already
exist; inventory ports, container/project names and mounted volumes before startup.
A new project name alone does not prevent a published-port collision.

`docker-compose.soorin-dev.yml` builds this source and uses separate named database
and data volumes. `docker-compose.models.yml` adds one optional `models` profile, a single
CPU model container with loopback ports 2811/2812/2813 and three separate
read-only cache mounts. Model download
needs an explicitly writable cache mount and never loads weights.

Start with [Pre-build validation](PREBUILD_VALIDATION.md). Perform expensive setup
only in the approved phase described in [Build handoff](BUILD_AND_TEST_HANDOFF.md).
Do not build/start a stack during a lightweight-only task. Use synthetic accounts,
KBs and Statements sources; never convert an existing folder source to Statements.

Production uses [Production deployment](PRODUCTION_DEPLOYMENT.md) and its explicit
Soorin image variable, not generic upstream-image Compose. Keep secrets outside Git.
The default CORS origin is the local frontend dev server; production overrides it
with the exact TLS origin. Runtime and model settings are separate: workspace
settings activate native clients; Python evaluation env vars do not.


## Next V1 disposable QA project (prepared, NOT RUN)

Use `soorin/config/qa.env.example` with existing `docker-compose.soorin-dev.yml`.
It sets COMPOSE_PROJECT_NAME=soorin-tkg-v1-qa, app 127.0.0.1:2526 and DB
127.0.0.1:2527. Verify port ownership again during the future build mission.
Volumes resolve to `soorin-tkg-v1-qa_soorin_sprint1_db` and
`soorin-tkg-v1-qa_soorin_sprint1_data`; no external volume/bind reuse is configured.
Replace the example DB password with an operator-owned secret before startup.
Always pass `--env-file` and `-p soorin-tkg-v1-qa` explicitly. Static check only:

```bash
docker compose --env-file soorin/config/qa.env.example -p soorin-tkg-v1-qa \
  -f docker-compose.soorin-dev.yml config --quiet
```

No build/up/down is authorized by this documentation. Existing labs at 1516/2516
must remain intact. Both E2E harnesses require explicit QA project/approved port
and verify app/db labels, exact project-owned mounts and loopback mappings before
any HTTP mutation. Offline preflight remains available without Docker access.
Use [manual preview](MANUAL_SOC_INGESTION.md) first; native_validation is the
canonical receipt harness, local_validation remains a legacy Statements harness.
Do not combine their sources. The optional models profile remains absent by default;
the development overlay's 2811–2813 bindings also need inventory before use.

## Makefile entry points for the disposable V1 QA build

The old `make e2e-live` command targets the pre-existing 2516 lab and is
intentionally disabled. The V1 QA commands below select an independent Compose
project and the isolated 2526/2527 ports. Run these only in the separately approved
local-build window, **after** verifying those ports are free and the target volumes
are new and disposable:

```bash
make qa-env-init        # writes .env.qa once with a random DB password, mode 0600
make qa-config          # static Compose validation; no startup
make qa-build           # builds the application image; next phase only
make qa-up QA_EXECUTE=YES  # starts only QA db/app; next phase only
make qa-native-e2e E2E_EXECUTE=YES  # runs synthetic native acceptance after ownership check
```

The generated `.env.qa` is Git-ignored. Keep `QA_ENV_FILE`, `QA_PROJECT`,
`QA_APP_PORT` and `QA_DB_PORT` aligned with the actual Compose publication.
The native acceptance tool verifies Docker project labels, ports and volume names
before making HTTP mutations; a Makefile target does not certify a container's
identity by itself. The older generic Makefile `build`, `up`, `health`, and
`migrations` targets still use the legacy Sprint-1 defaults. Do not use those
for V1 QA. Do not run destructive cleanup against any pre-existing stack.

## Historical QA model compatibility service

The previous `embedding`, `reranker`, and `ner` Compose services are replaced
with a single service named `models`. The shared image runs three separate role
listeners on internal ports 8080/8081/8082 while preserving host-loopback ports
2811/2812/2813. The app and DB containers remain unchanged. To build and
create only the model container:

```bash
make qa-model-config
make qa-model-build
make qa-model-create
docker volume ls --filter name=soorin-tkg-v1-qa_soorin_
```

Download and verify all three pinned snapshots separately using the exact
commands in [Model artifact management](MODEL_ARTIFACT_MANAGEMENT.md).
Then `make qa-model-up QA_EXECUTE=YES` starts only the consolidated model
container, never the app or DB. Health checks require all three listeners.
The old single embedding image is harmless but not required; never prune
unrelated images or any cache volume. All three weights load on startup, so
observe memory headroom before enabling the profile.

## Regional registry and package-mirror recovery

When the source-build fails on `deb.debian.org` (especially the Bookworm
security Packages index), use the mirror-enabled Dockerfiles committed in
`fix/docker-registry-apt-pypi-mirrors`. APT inside the image now tries signed
Bookworm sources in order: ArvanCloud, Metanet, HuaweiCloud. Each attempt
sets both the main/update and security repository URLs, uses the stock Debian
archive keyring, and fails closed if all mirrors fail. **No host APT settings
or Docker daemon settings are changed.**

The default base images are mirrored via `docker.arvancloud.ir` for Node 20
slim, Rust 1.99.1 slim Bookworm and Debian Bookworm slim. The three image ARGs
can be overridden independently in `.env.qa` or using the Compose build
arguments. Rust's build and runtime Linux versions must remain compatible.
If an Arvan base tag or APT endpoint is unavailable in your network, first
confirm the actual endpoint, then override that specific argument. A registry
proxy does not imply that its Debian APT directory is mirrored.

The UI installs its committed pnpm lockfile from Liara npm, falling back
to the official registry. Optional CPU model images install the pinned
`torch==2.6.0+cpu` wheel from the PyTorch CPU index **with `--no-deps`**, then resolve its transitive dependencies and the remaining service requirements through Liara PyPI with Chabokan fallback. The separation is necessary because the PyTorch index may direct dependencies to `files.pythonhosted.org` even when the CPU wheel itself downloads from `download-r2.pytorch.org`. After installation, `pip check` and an exact `2.6.0+cpu` / no-CUDA assertion reject mismatched installations. If the PyTorch wheel CDN itself cannot be reached, this fix does not bypass that separate network dependency. The locked CPU wheel is never
replaced by a GPU build. Hugging Face snapshots and the Rust crates.io registry
are **separate network dependencies** and do not use these mirrors automatically.

Do not reset a failed build with `--no-cache`, `docker system prune`, or
volume removal. The already-completed frontend and base-image layers can be
reused. Keep the existing `.env.qa` and its database password unchanged.

From the project root, after `git fetch personal` and fast-forwarding to the
approved mirror-fix commit:

```bash
# One-time port and registry smoke probes, outside the image build.
getent hosts docker.arvancloud.ir mirror.arvancloud.ir
curl -IL --connect-timeout 5 --max-time 15 \
  https://mirror.arvancloud.ir/debian/dists/bookworm/InRelease
curl -IL --connect-timeout 5 --max-time 15 \
  https://mirror.arvancloud.ir/debian-security/dists/bookworm-security/InRelease

# Static check: no services or volumes changed.
docker compose --env-file .env.qa -p soorin-tkg-v1-qa \
  -f docker-compose.soorin-dev.yml config --quiet

# Resume prior failed Docker build, preserving BuildKit caches.
set -o pipefail
timeout 1800s docker compose --env-file .env.qa -p soorin-tkg-v1-qa \
  -f docker-compose.soorin-dev.yml build --progress=plain app \
  2>&1 | tee /tmp/soorin-tkg-v1-mirror-build.log
```

Only if the Arvan APT URLs are unreachable, set
`APT_PRIMARY_DEBIAN_URL` and `APT_PRIMARY_SECURITY_URL` in the ignored
`.env.qa` to a tested signed Debian repository mirror pair; the built-in
fallbacks also run automatically on failure. Never use
`[trusted=yes]`, `--allow-unauthenticated`, `curl -k`, or
`Acquire::AllowInsecureRepositories` to force installation.
