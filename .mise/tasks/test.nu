#!/usr/bin/env nu

#MISE description="Run unit tests"
#MISE alias="t"
#MISE depends=["lint"]

cargo test
