FROM swift:6.3.2-noble@sha256:c4336909a71b2e69b884f4078cdf98c0cd081911632cb349ef72abc4cbed69fc AS compiler
COPY apple.swift /src/apple.swift
RUN swiftc -I /usr/lib/swift/host -L /usr/lib/swift/host /src/apple.swift -o /apple-check

FROM python:3.13-slim-bookworm@sha256:f0fa218d5b06f9b9235024fa061cde2cb141f726de52134471053d2d9b5324a3 AS python
WORKDIR /src
COPY apple.py test_apple.py /src/tools/analyzers/
RUN --network=none python3 -B -m unittest tools.analyzers.test_apple

FROM ghcr.io/realm/swiftlint:0.65.1@sha256:f47e083201e47a136cda5ae847595bfe00226c444ca226fa74fa5dc648a9b057
COPY --from=python /usr/local/ /usr/local/
COPY --from=compiler /usr/lib/swift/linux/libswiftSwiftOnoneSupport.so /usr/lib/swift/host/libSwiftDiagnostics.so /usr/lib/swift/host/libSwiftParser.so /usr/lib/swift/host/libSwiftSyntax.so /usr/lib/
COPY --from=compiler /apple-check /usr/local/bin/
COPY --from=python /src/tools/analyzers/apple.py /opt/alchemi/
COPY --chmod=0555 osv-scanner /usr/local/bin/
COPY db/ /opt/alchemi/db/
ENV OSV_SCANNER_LOCAL_DB_CACHE_DIRECTORY=/opt/alchemi/db
RUN echo '[]' | /usr/local/bin/apple-check
