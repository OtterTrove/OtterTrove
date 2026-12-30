ARG BASE_REGISTRY=docker.io/library
FROM ${BASE_REGISTRY}/node:22-bookworm-slim AS ui
RUN npm install -g pnpm@11.18.0
WORKDIR /src/ui
COPY ui/package.json ui/pnpm-lock.yaml ui/pnpm-workspace.yaml ./
RUN pnpm install --frozen-lockfile
COPY ui/ ./
RUN pnpm build

FROM ${BASE_REGISTRY}/rust:1.92-bookworm AS engine
WORKDIR /src
COPY Cargo.toml Cargo.lock VERSION ./
COPY shared/ shared/
COPY engine/ engine/
COPY contracts/sources.json contracts/sources.json
RUN cargo build --release --locked -p ottertrove-engine

FROM ghcr.io/astral-sh/uv:0.10.11 AS uv
FROM ${BASE_REGISTRY}/python:3.12-slim-bookworm AS python
COPY --from=uv /uv /usr/local/bin/uv
WORKDIR /app/worker
COPY worker/pyproject.toml worker/uv.lock ./
RUN uv sync --frozen --no-dev --extra ai

FROM ${BASE_REGISTRY}/python:3.12-slim-bookworm
RUN groupadd --gid 1000 ottertrove && useradd --uid 1000 --gid ottertrove --create-home ottertrove \
    && mkdir -p /var/lib/ottertrove /media && chown ottertrove:ottertrove /var/lib/ottertrove
WORKDIR /app
COPY --from=engine /src/target/release/ottertrove-engine /usr/local/bin/ottertrove-engine
COPY --from=python /app/worker/.venv /app/worker/.venv
COPY worker/worker.py /app/worker/worker.py
COPY worker/src /app/worker/src
COPY contracts/sources.json /app/contracts/sources.json
COPY --from=ui /src/ui/dist /app/ui/dist
ENV PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1
USER 1000:1000
EXPOSE 8765 8766
HEALTHCHECK --interval=30s --timeout=5s CMD ["python", "-c", "import urllib.request; urllib.request.urlopen('http://127.0.0.1:8765/api/v1/health',timeout=3)"]
ENTRYPOINT ["ottertrove-engine", "serve"]
CMD ["--listen", "0.0.0.0:8765", "--data-dir", "/var/lib/ottertrove", "--worker-python", "/app/worker/.venv/bin/python", "--worker-script", "/app/worker/worker.py", "--dist", "/app/ui/dist"]
