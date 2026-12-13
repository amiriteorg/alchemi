# Optional isolated runtime for browser journeys. Build using an empty context.
FROM node:24-alpine
RUN apk add --no-cache chromium ttf-dejavu \
    && npm install --prefix /opt/alchemi --ignore-scripts --no-audit --no-fund --no-save playwright-core@1.58.2 axe-core@4.11.1
