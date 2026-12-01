# The same checks CI runs. `just check` before you push.
check:
    shellcheck install.sh
    cargo test --locked
    cargo run --locked --quiet -- check
