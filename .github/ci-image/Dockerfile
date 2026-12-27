FROM archlinux@sha256:ff915a70e9b20e35d4bd0b596df4d5955ad252c3df03b9fcc8f71890ea5ae334
LABEL org.opencontainers.image.source=https://github.com/reprise-project/reprise-desktop
# The archive date names the repos' state, so a new rustc, clippy or Mesa reaches CI only
# through a commit that bumps it.
ARG ARCH_ARCHIVE=2026/12/27
COPY pacman.sh /tmp/ci/pacman.sh
COPY ci-image/ /tmp/ci/ci-image/
RUN bash /tmp/ci/ci-image/setup.sh && rm -rf /tmp/ci /var/cache/pacman/pkg/*
