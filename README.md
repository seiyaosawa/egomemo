# Memo Workspace

Memo Workspace is a native macOS Rust rewrite of [egomemo](https://github.com/seiyaosawa/egomemo).
Write Markdown alongside PDFs, images, Mermaid diagrams, static HTML, and a shell.
Each tab supports up to five panes.

## Build and install

On an Apple Silicon Mac with macOS 13 or later, install Xcode Command Line Tools
and [rustup](https://rustup.rs/). From the directory containing `Cargo.toml`, run:

```sh
./scripts/dist-mac.sh
```

Open the DMG in `release/` and drag **Memo Workspace** to **Applications**.
This local build uses ad hoc signing and has no Apple notarization.

Quit egomemo before opening Memo Workspace. The two apps use the same
`~/Library/Application Support/egomemo` directory so Memo Workspace can open your
existing notes and workspace. Run them one at a time.

See the [user and development guide](docs/guide.md) and [contribution guide](CONTRIBUTING.md).

The code is available under the [GPLv3](LICENSE). See the [dependency notices](THIRD-PARTY.md)
and [branding notes](BRANDING.md).

[日本語](README.ja.md)
