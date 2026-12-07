# Memo Workspace ガイド

[English](guide.md)

## ワークスペースを使う

- **⌘N** で Markdown メモを作成します。ペインのメニューでソース、書式付き Markdown、プレビューを切り替えます。書式付き Markdown でも記号は編集できます。
- **⌘O** でファイルを取り込みます。選んだファイルをメモフォルダにコピーします。Finder からペインにドロップすると、そのペインでコピーを開きます。
- **表示 → 右に分割** または **下に分割** で資料を並べます。ペインのタイトルをドラッグすると移動でき、境界線をドラッグするとサイズが変わります。
- **⌘P** でファイル名やパス、**⇧⌘F** で本文を検索します。**⌃`** でペインにターミナルを開きます。
- メモのメニューでフォルダ作成、ブックマーク、ゴミ箱への移動、書き出しができます。保存前の編集を確認するには、**ファイル → 下書きを復旧** を開きます。
- **⌘E** で書き出します。Markdown の書き出しにはローカルの添付画像を含められます。

## 既存データ

保存先は `~/Library/Application Support/egomemo` です。この中に `notes` フォルダと、設定・セッション・ゴミ箱・復旧用の JSON があります。egomemo を終了してから Memo Workspace を開いてください。両方を使うときは片方ずつ起動します。

## 静的 HTML の表示

静的 HTML は独立した WebKit ビューに表示します。表示前にマークアップを整え、スクリプト・外部通信と別ページへの遷移を制限しています。Markdown、構造化データ、Mermaid、PTY は Rust で処理し、PDF の表示には macOS の PDFKit を使います。

## ソースからビルド

Apple Silicon Mac に Xcode Command Line Tools と rustup をインストールします。使用する Rust のバージョンは `rust-toolchain.toml` にあります。

```sh
./scripts/dist-mac.sh
```

`release/` に DMG ができます。普段のメモを使わずに開発版を起動する場合は、次のコマンドを使います。

```sh
EGOMEMO_PROFILE="$(mktemp -d)" cargo run --locked
```

変更を提出する前に次のチェックを実行します。

```sh
cargo fmt --all -- --check
cargo check --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```
