#!/bin/sh
# Builds the wasm core and puts it beside the page. Serve rust/web/ over http.
set -e
cd "$(dirname "$0")/.."
cargo build --release -p dingbat-web --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/dingbat_web.wasm web/dingbat_web.wasm
ls -l web/dingbat_web.wasm
