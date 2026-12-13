# Optional test runtime. Build with an empty context, then pass the local image ID.
FROM python:3.13-alpine
RUN python -m pip install --no-cache-dir --disable-pip-version-check \
    pytest==9.0.2 iniconfig==2.3.1 packaging==26.4 pluggy==1.7.0 Pygments==2.21.0
