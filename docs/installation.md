# Installation

## With pip or uv

=== "pip"

    ```
    pip install djlint-rs
    ```

=== "uv, in a project"

    ```
    uv add --dev djlint-rs
    ```

=== "uv, for every project"

    ```
    uv tool install djlint-rs
    ```

=== "uv, without installing"

    ```
    uvx djlint-rs templates/
    ```

The packages hold a program that needs nothing else, so any Python from 3.8 on
will do. There is one for each of these:

| System | Processor |
|---|---|
| Linux | x86-64, ARM64 |
| macOS | Intel, Apple silicon |
| Windows | x86-64 |

Elsewhere, pip builds it from source, which takes a Rust toolchain and a C
compiler.

## Without Python

Download the program from the
[releases page](https://github.com/marcsanz-dev/djlint-rs/releases) and put it
in a folder of your `PATH`. `SHA256SUMS` has the checksums.

!!! note "On macOS, download it from the terminal"

    The program is not signed with an Apple developer certificate. macOS blocks
    such programs when a browser downloads them, but not when `curl` does:

    ```
    curl -fsSL https://github.com/marcsanz-dev/djlint-rs/releases/download/v0.1.2/djlint-rs-v0.1.2-aarch64-apple-darwin.tar.gz | tar -xz
    ```

    That one is for Apple silicon; for Intel, write `x86_64` in place of
    `aarch64`. If you have used a browser already, run
    `xattr -d com.apple.quarantine djlint-rs` in the folder of the program.

## From source

With a stable [Rust toolchain](https://rustup.rs) and a C compiler:

```
cargo install --git https://github.com/marcsanz-dev/djlint-rs
```

On Linux and macOS, set `PCRE2_SYS_STATIC=1` to build in the version of PCRE2
that djlint-rs is tested with, rather than use the one on the system.
