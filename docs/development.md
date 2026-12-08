# Development

You need the Rust toolchain that `rust-toolchain.toml` names.

```
cargo build --release
cargo test --workspace
tools/check.sh          # everything CI runs; before every push
tools/check.sh clippy   # only one of its parts: format, clippy, tests, licenses or markdown
```

`tools/check.sh` also needs two tools:

```
cargo install --locked cargo-deny
cargo install --locked --git https://github.com/emuforge/forge forge-docs
```

## Watching the original

For a console that runs a program of its own (a BIOS, a boot ROM, a chip's firmware): with a dump of
**your own** console, the developer program runs it in place of ours and compares each call with ours
where it meets the game, without showing its bytes
([the harness's rules](https://github.com/emuforge/harness/blob/main/guides/firmware.md)). It is the
`firmware` feature, off by default and in no build that is published:

```
cargo build --release -p pcemu-dev --features firmware
pcemu-dev compare GAME --firmware DUMP --frames 2400
```

Over many games, forge's `tools/firmware.py` ranks the routines by how many games ours changes.

## This documentation

It is the Markdown in `docs/`, and emuforge.org makes the pages. The harness says
[how it is written](https://github.com/emuforge/harness/blob/main/guides/documentation.md).
