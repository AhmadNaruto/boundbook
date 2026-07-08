#!/usr/bin/env nu

#MISE description="Build the `boundbook` library"
#MISE alias="b"
#MISE sources=["Cargo.toml", "src/**/*.rs"]

cargo build -j (sys cpu | length) --profile release
