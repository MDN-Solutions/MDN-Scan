
# syntax=docker/dockerfile:1

# ============================================================
# MDN SCAN - CLI CONTAINER
# Platform: linux/amd64
# ============================================================

# ------------------------- GLOBAL VARIABLES -----------------

ARG BASE_IMAGE=ubuntu:24.04@sha256:168a88cc61bdd95c8f871e3903d4e0a525e340c2b28a70dadd6d1503ecc7c391
ARG TARGETARCH=amd64

ARG RUSTUP_VERSION=1.29.3
ARG RUSTUP_SHA256=b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55
ARG RUST_VERSION=1.100.1

ARG DEV_USER=ubuntu
ARG DEV_UID=1000
ARG DEV_GID=1000

ARG APP_USER=mdn
ARG APP_UID=10001
ARG APP_GID=10001
ARG APP_DATA=/data

# ============================================================
# DEVELOPMENT STAGE
# ============================================================

FROM ${BASE_IMAGE} AS dev

ARG TARGETARCH
ARG RUSTUP_VERSION
ARG RUSTUP_SHA256
ARG RUST_VERSION
ARG DEV_USER
ARG DEV_UID
ARG DEV_GID

ENV DEBIAN_FRONTEND=noninteractive \
    RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    CARGO_TERM_COLOR=always \
    LANG=C.UTF-8 \
    LC_ALL=C.UTF-8 \
    PATH=/usr/local/cargo/bin:${PATH}

RUN test "${TARGETARCH}" = "amd64" \
    && apt-get update \
    && apt-get install -y --no-install-recommends \
        binutils \
        ca-certificates \
        clang-20 \
        clang-format-20 \
        clang-tidy-20 \
        cmake \
        curl \
        file \
        g++ \
        git \
        libclang-rt-20-dev \
        ninja-build \
        passwd \
        python3 \
    && rm -rf /var/lib/apt/lists/* \
    && for tool in clang clang++ clang-format clang-tidy; do \
        ln -s "/usr/bin/${tool}-20" "/usr/local/bin/${tool}"; \
    done

# Reuse Ubuntu's existing user/group when available.
RUN if ! getent group "${DEV_GID}" >/dev/null; then \
        groupadd --gid "${DEV_GID}" "${DEV_USER}"; \
    fi \
    && if ! id -u "${DEV_USER}" >/dev/null 2>&1; then \
        useradd \
            --uid "${DEV_UID}" \
            --gid "${DEV_GID}" \
            --create-home \
            --shell /bin/bash \
            "${DEV_USER}"; \
    fi \
    && mkdir -p "${CARGO_HOME}" "${RUSTUP_HOME}" \
    && chown -R "${DEV_UID}:${DEV_GID}" "${CARGO_HOME}" "${RUSTUP_HOME}"

# Install pinned Rust toolchain.
RUN curl --proto '=https' --tlsv1.2 -fsSLo /tmp/rustup-init \
        "https://static.rust-lang.org/rustup/archive/${RUSTUP_VERSION}/x86_64-unknown-linux-gnu/rustup-init" \
    && echo "${RUSTUP_SHA256}  /tmp/rustup-init" | sha256sum -c - \
    && chmod +x /tmp/rustup-init \
    && /tmp/rustup-init -y \
        --no-modify-path \
        --profile minimal \
        --default-toolchain "${RUST_VERSION}" \
        --component clippy,rustfmt \
    && rm /tmp/rustup-init \
    && chown -R "${DEV_UID}:${DEV_GID}" "${CARGO_HOME}" "${RUSTUP_HOME}" \
    && rustc --version \
    && cargo --version

USER ${DEV_USER}
WORKDIR /workspace

# ============================================================
# TEST STAGE
# ============================================================

FROM dev AS test

ARG DEV_USER
ARG DEV_UID
ARG DEV_GID

USER root
WORKDIR /src

ENV TMPDIR=/tmp \
    TMP=/tmp \
    TEMP=/tmp \
    CARGO_TARGET_DIR=/src/target

# Prepare writable build directories.
RUN mkdir -p /src/target /src/stage /tmp \
    && chown -R "${DEV_UID}:${DEV_GID}" /src /tmp

# Copy Cargo manifests first for dependency caching.
COPY --chown=1000:1000 Cargo.toml Cargo.lock ./
COPY --chown=1000:1000 .cargo .cargo
COPY --chown=1000:1000 ext-data/Cargo.toml ext-data/Cargo.toml

RUN mkdir -p ext-data/src/bin \
    && touch ext-data/src/lib.rs \
              ext-data/src/bin/mdn-scan-km.rs \
              ext-data/src/bin/mdn-scan-remap.rs \
    && chown -R "${DEV_UID}:${DEV_GID}" /src

USER ${DEV_USER}

RUN cargo fetch --locked

USER root

# Copy project sources.
COPY --chown=1000:1000 . .

# ============================================================
# BUILD, TEST AND HARDENING
# ============================================================

# Corrosion creates temporary Cargo target directories at the
# filesystem root. Build as root in this isolated test stage.
RUN cmake --preset ci-gcc \
    && cmake --build --preset ci-gcc \
    && ctest --preset ci-gcc \
    && cargo test --workspace --all-features --locked \
    && cmake --install build/ci-gcc --prefix /src/stage \
    && test -x /src/stage/bin/mdn-scan \
    && test -x /src/stage/bin/mdn-scan-km \
    && test -x /src/stage/bin/mdn-scan-remap \
    && scripts/check-hardening.sh \
        --require-cet /src/stage/bin/mdn-scan \
    && scripts/check-hardening.sh \
        /src/stage/bin/mdn-scan-km \
        /src/stage/bin/mdn-scan-remap

# ============================================================
# RUNTIME STAGE - CLI ONLY
# ============================================================

FROM ${BASE_IMAGE} AS runtime

ARG APP_USER
ARG APP_UID
ARG APP_GID
ARG APP_DATA

ENV APP_HOME=/home/${APP_USER} \
    APP_DATA=${APP_DATA} \
    LANG=C.UTF-8 \
    LC_ALL=C.UTF-8 \
    PATH=/usr/local/bin:${PATH}

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates \
        libgcc-s1 \
        libstdc++6 \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid "${APP_GID}" "${APP_USER}" \
    && useradd \
        --uid "${APP_UID}" \
        --gid "${APP_GID}" \
        --create-home \
        --shell /usr/sbin/nologin \
        "${APP_USER}" \
    && mkdir -p "${APP_DATA}" \
    && chown "${APP_UID}:${APP_GID}" "${APP_DATA}"

# Only CLI executables.
COPY --from=test /src/stage/bin/mdn-scan /usr/local/bin/mdn-scan
COPY --from=test /src/stage/bin/mdn-scan-km /usr/local/bin/mdn-scan-km
COPY --from=test /src/stage/bin/mdn-scan-remap /usr/local/bin/mdn-scan-remap

ENV HOME=${APP_HOME}

USER ${APP_USER}
WORKDIR ${APP_DATA}

VOLUME ["/data"]

ENTRYPOINT ["mdn-scan"]
CMD ["--help"]
