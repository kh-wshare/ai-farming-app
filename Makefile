# Shortcuts for local development. Run `make help` to list them.

# Load .env (copied from .env.example) into every target, if present.
ifneq (,$(wildcard .env))
include .env
export
endif
.PHONY: help install up down schema schema-status seed ingest weather engine api loadsim web mobile test it loadtest loadtest-sweep lint contrast

help: ## List commands
	@grep -hE '^[a-z-]+:.*##' $(firstword $(MAKEFILE_LIST)) | awk -F':.*## ' '{printf "  %-10s %s\n", $$1, $$2}'

up: ## Start ScyllaDB, MQTT, NATS, Prometheus, Grafana
	docker compose up -d
	@echo "Waiting for ScyllaDB…"; until docker compose exec -T scylla cqlsh -e 'DESCRIBE KEYSPACES' >/dev/null 2>&1; do sleep 3; done; echo "ScyllaDB ready"

down: ## Stop containers (data kept in the scylla-data volume)
	docker compose down

schema: ## Create keyspace and apply schema/ migrations (farm-migrate)
	cd backend && cargo run -q -p farm-migrate

schema-status: ## Show which schema/ migrations are applied
	cd backend && cargo run -q -p farm-migrate -- status

seed: ## Load sample farm, fields and devices
	scripts/seed.sh

ingest: ## Run farm-ingest
	cd backend && METRICS_ADDR=0.0.0.0:9101 cargo run -p farm-ingest

weather: ## Run the weather puller (Open-Meteo, hourly)
	cd backend && METRICS_ADDR=0.0.0.0:9104 cargo run -p farm-ingest --bin weather

engine: ## Run farm-engine
	cd backend && METRICS_ADDR=0.0.0.0:9102 cargo run -p farm-engine

api: ## Run farm-api on :8080
	cd backend && METRICS_ADDR=0.0.0.0:9103 cargo run -p farm-api

loadsim: ## Publish readings for SIM_FIELDS fields (default 50)
	cd backend && cargo run --release -p farm-loadsim

web: ## Run the agronomist dashboard on :5173
	cd web && npm run dev

mobile: ## Start Expo (scan the QR code with Expo Go or run on a simulator)
	cd mobile && npm run start

install: ## Install web and mobile dependencies from their lockfiles (npm ci)
	cd web && npm ci
	cd mobile && npm ci

test: ## Lint, unit tests and builds, same as CI (no database needed)
	@for app in web mobile; do [ -d $$app/node_modules ] || { echo "$$app/node_modules is missing: run make install first"; exit 1; }; done
	cd backend && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
	cd web && npm run lint && npm run build
	cd mobile && npm run lint && npm run typecheck
	node scripts/check-contrast.mjs

contrast: ## Check theme text contrast (≥ 4.5:1) in web and mobile, light and dark
	node scripts/check-contrast.mjs

it: ## Integration tests against local ScyllaDB and MQTT (after `make up schema`)
	cd backend && cargo test --workspace -- --ignored

loadtest: ## CI load test with pass/fail gates (after `make up schema`; LOAD_* to tune)
	scripts/loadtest.sh

loadtest-sweep: ## Scale sweep 50 → 1,000 → 10,000 loops with a p99 chart (after `make up schema`; ~20 min)
	scripts/loadtest-sweep.sh
