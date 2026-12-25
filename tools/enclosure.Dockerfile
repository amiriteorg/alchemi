# A stand-in for a project's machine, for tools/enclosure.test.mjs only. Build
# tools/browser.Dockerfile first and use an empty context here as well.
FROM alchemi-browser:local
RUN apk add --no-cache git python3 py3-pytest
