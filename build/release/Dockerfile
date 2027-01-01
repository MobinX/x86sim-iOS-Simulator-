# x86Sim release build environment (the same packages as CI's ubuntu-24.04 runner, build/release/deps-ubuntu.sh).
# Local check of the CI build: build/release/docker-build.sh
FROM ubuntu:24.04
COPY deps-ubuntu.sh /tmp/deps-ubuntu.sh
RUN sh /tmp/deps-ubuntu.sh && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -fsSL -o /tmp/rustup-init https://static.rust-lang.org/rustup/archive/1.29.4/x86_64-unknown-linux-gnu/rustup-init \
	&& echo "dd881cd289f588cae10e098b675fe77e2dc66cba7246a2ef2381f33a0f363c13  /tmp/rustup-init" | sha256sum -c --quiet \
	&& chmod +x /tmp/rustup-init && /tmp/rustup-init -y --profile minimal --default-toolchain stable && rm /tmp/rustup-init && chmod -R a+rwX /opt/cargo /opt/rustup
