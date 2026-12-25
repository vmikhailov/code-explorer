FROM debian:bookworm-slim

ARG TARGETARCH
ARG CE_VERSION=2.5.10

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl tar \
    && rm -rf /var/lib/apt/lists/*

RUN ARCH=$([ "$TARGETARCH" = "arm64" ] && echo "linux-arm64" || echo "linux-x64") \
    && (curl -fsSL "https://github.com/vmikhailov/code-explorer/releases/download/v${CE_VERSION}/ce-${ARCH}.tar.gz" \
        || curl -fsSL "https://github.com/vmikhailov/code-explorer/releases/latest/download/ce-${ARCH}.tar.gz") \
       | tar -xz -C /usr/local/bin \
    && chmod +x /usr/local/bin/ce

WORKDIR /workspace
ENTRYPOINT ["/usr/local/bin/ce", "mcp"]
