FROM semgrep/semgrep:1.185.0@sha256:67518c174185a2043fdbed16c70631b79209499b3671178e7194379b48295a0d
COPY --chmod=0555 gitleaks osv-scanner /usr/local/bin/
COPY semgrep.yml gitleaks.toml /opt/alchemi/
COPY db/ /opt/alchemi/db/
ENV OSV_SCANNER_LOCAL_DB_CACHE_DIRECTORY=/opt/alchemi/db
