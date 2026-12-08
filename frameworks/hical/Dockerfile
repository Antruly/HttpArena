# HttpArena — Hical C++20/26 Web Framework
# 多阶段 Docker 构建
#
# 第一阶段：编译 Hical 框架 + HttpArena benchmark 服务器
# 第二阶段：精简运行镜像

# --- 构建阶段 ---
FROM ubuntu:24.04 AS builder

ENV DEBIAN_FRONTEND=noninteractive

RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates gcc-14 g++-14 cmake ninja-build git \
        libboost-all-dev libssl-dev libgtest-dev zlib1g-dev libpq-dev \
    && rm -rf /var/lib/apt/lists/*

# Clone Hical（包含 HttpArena benchmark 文件在 docker/HttpArena/ 下）
# HICAL_REF is pinned so builds are reproducible; bump it when re-running benchmarks.
# 2ac761b is the first commit with the connection cap and TLS 1.3 knobs the
# held-connection profiles need.
ARG HICAL_REPO=https://github.com/Hical61/Hical.git
ARG HICAL_REF=2ac761b40de3cc1fa5f39aebdab292af941b2840

WORKDIR /src
RUN git init . && \
    git remote add origin ${HICAL_REPO} && \
    git fetch --depth 1 origin ${HICAL_REF} && \
    git checkout FETCH_HEAD

RUN cmake -B build -G Ninja \
        -DCMAKE_BUILD_TYPE=Release \
        -DCMAKE_C_COMPILER=gcc-14 \
        -DCMAKE_CXX_COMPILER=g++-14 \
        -DCMAKE_CXX_FLAGS="-march=native -mtune=native" \
        -DHICAL_BUILD_HTTPARENA=ON \
        -DHICAL_WITH_DATABASE=ON \
        -DHICAL_WITH_PGSQL=ON \
        -DHICAL_BUILD_TESTS=OFF \
        -DHICAL_BUILD_EXAMPLES=OFF \
    && cmake --build build --target httparena_server -j$(nproc) \
    && strip build/httparena_server

# --- 运行阶段（最小镜像） ---
FROM ubuntu:24.04

RUN apt-get update && apt-get install -y --no-install-recommends \
        libboost-json1.83.0 libssl3t64 zlib1g libpq5 \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /src/build/httparena_server /server

# The runner only injects DATABASE_* for async-db and fortunes, and there is
# no general way to pass per-framework env, so the held-connection settings
# have to live here. A high cap costs nothing for the other profiles, and
# pinning TLS to 1.3 is harmless for them too since the clients already offer it.
ENV HICAL_MAX_CONNECTIONS=1200000
ENV HICAL_TLS_MIN_13=1

EXPOSE 8080

CMD ["/server"]
