# Cross-compiles the desktop app for Windows (x86_64) using mingw-w64.
# Runs as a linux/amd64 image (emulated on Apple Silicon via Rosetta).
#
# Build the image (from the repo root: it copies the two scripts it runs):
#   docker build --platform linux/amd64 -t dingbat-win-cross \
#     -f tools/docker/windows-cross/Dockerfile .github/scripts
# Build dingbat.exe (from the repo root; crates are fetched first, outside):
#   (cd rust && cargo fetch --locked)
#   docker run --rm --platform linux/amd64 \
#     -v "$PWD":/src -v "$HOME/.cargo/registry":/usr/local/cargo/registry -w /src \
#     dingbat-win-cross sh -c \
#     '.github/scripts/build-webrtc.sh deps/webrtc --mingw && tools/docker/windows-cross/build.sh'
# (deps/webrtc is kept between runs; skip that half once it is built.)
#
# rust.yml's toolchain, as build-artifacts.yml's windows job uses. The digest
# (the tag's multi-arch index) holds it to the image checked; bump both together.
FROM rust:1.97.1-bookworm@sha256:0e2bcaef56d041a486784e54104a81aebe0da44bd03019bd70bc0401e42e4a97

# Acquire::Retries rides out transient mirror 5xx.
RUN apt-get -o Acquire::Retries=5 update \
    && apt-get -o Acquire::Retries=5 install -y --no-install-recommends \
        mingw-w64 cmake make curl ca-certificates pkg-config \
    && rm -rf /var/lib/apt/lists/* \
    && rustup target add x86_64-pc-windows-gnu
# bookworm's gcc 12 has std::thread (libdatachannel's) only in the posix
# thread model; build.rs links its winpthread statically.
RUN update-alternatives --set x86_64-w64-mingw32-gcc /usr/bin/x86_64-w64-mingw32-gcc-posix \
    && update-alternatives --set x86_64-w64-mingw32-g++ /usr/bin/x86_64-w64-mingw32-g++-posix

# SDL 3 for mingw, built static from source (its mingw devel package has
# only the DLL); found through its .pc file.
COPY build-sdl3.sh retry.sh /tmp/sdl3/
RUN /tmp/sdl3/build-sdl3.sh /opt/sdl3-mingw --mingw && rm -rf /tmp/sdl3
ENV PKG_CONFIG_ALLOW_CROSS=1 PKG_CONFIG_LIBDIR=/opt/sdl3-mingw/lib/pkgconfig

WORKDIR /src
