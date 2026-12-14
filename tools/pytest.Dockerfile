# Optional test runtime. Build with an empty context, then pass the local image ID.
FROM python:3.13-alpine AS base
RUN python -m pip install --no-cache-dir --disable-pip-version-check \
    pytest==9.0.2 iniconfig==2.3.1 packaging==26.4 pluggy==1.7.0 Pygments==2.21.0

# Build explicitly with --target asyncio. Keep the default runtime plugin-free.
FROM base AS asyncio
RUN echo 'pytest-asyncio==1.5.0 --hash=sha256:557f255ee03cc84f84a8d5f438bc9c6e0f714bf86970ae743c7ecb5a38d7e07d' | \
    python -m pip install --no-cache-dir --disable-pip-version-check \
    --only-binary=:all: --require-hashes -r /dev/stdin && python -m pip check

FROM base AS standard
