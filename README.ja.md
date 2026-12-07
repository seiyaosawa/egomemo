# Memo Workspace

Memo Workspace は [egomemo](https://github.com/seiyaosawa/egomemo) を Rust で書き直した macOS アプリです。Markdown メモと PDF・画像・Mermaid・静的 HTML・ターミナルを、1タブあたり最大5ペインで並べて使えます。

## ビルドとインストール

macOS 13 以降の Apple Silicon Mac に Xcode Command Line Tools と [rustup](https://rustup.rs/) をインストールします。`Cargo.toml` があるディレクトリで実行します。

```sh
./scripts/dist-mac.sh
```

`release/` にできた DMG を開き、**Memo Workspace** を **Applications** にドラッグします。ローカルビルドはアドホック署名で、Apple の公証はありません。

Memo Workspace を開く前に egomemo を終了してください。既存のメモやワークスペースを開けるよう、両アプリは `~/Library/Application Support/egomemo` を使います。起動は片方ずつ行ってください。

[使い方と開発ガイド](docs/guide.ja.md) · [コントリビュートガイド](CONTRIBUTING.md) · [English](README.md)

ソースコードは [GPLv3](LICENSE) です。[同梱ライブラリ](THIRD-PARTY.md) と [名称・アイコン](BRANDING.md) の表記も参照してください。
