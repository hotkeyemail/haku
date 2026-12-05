# Runs the control plane's registry migrations and seed command.
FROM oven/bun:1.4.5-slim
WORKDIR /app
COPY package.json bun.lock ./
COPY apps/api apps/api
RUN bun install --frozen-lockfile --ignore-scripts
WORKDIR /app/apps/api
USER bun
