# Memo Workspace guide

[日本語](guide.ja.md)

## Use the workspace

- Press **⌘N** to create a Markdown note. The pane menu switches between source, formatted Markdown, and preview. Formatted Markdown keeps source characters editable.
- Press **⌘O** to import files. The app copies the selection into Notes. Drag a document from Finder onto a pane to open its copy there.
- Choose **View → Split Right** or **Split Down** to place a reference beside the note. Drag pane titles to rearrange them. Drag the divider to resize the panes.
- Press **⌘P** to search by name or path, **⇧⌘F** to search contents, or **⌃`** to start a shell in a pane.
- Use the Notes menu to make folders, bookmark a file, move selected files to Trash, or export copies. Open **File → Recover Drafts** to inspect unsaved work.
- Press **⌘E** to export. Markdown exports can include local image attachments.

## Existing data

The normal profile is `~/Library/Application Support/egomemo`.
It contains the `notes` folder and JSON files for preferences, workspace, Trash, and recovery.
Close egomemo before launching Memo Workspace. Use the two builds one at a time.

## Static HTML preview

Static HTML runs in a dedicated WebKit view with scripts disabled, sanitized markup, restricted navigation, and a content policy that blocks external requests. Markdown output, structured data, Mermaid, and PTY processing use Rust. PDF panes use macOS PDFKit.

## Build from source

Install Xcode Command Line Tools and rustup on an Apple Silicon Mac. The repository declares the Rust toolchain in `rust-toolchain.toml`.

```sh
./scripts/dist-mac.sh
```

The DMG is written to `release/`. For an isolated development run:

```sh
EGOMEMO_PROFILE="$(mktemp -d)" cargo run --locked
```

Run the required checks on the final diff:

```sh
cargo fmt --all -- --check
cargo check --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```
