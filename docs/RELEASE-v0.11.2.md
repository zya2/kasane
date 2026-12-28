# Kasane v0.11.2

After Effects代替の自作モーショングラフィックスソフト（Rust + egui + FFmpeg、Windows単体exe、FFmpeg同梱）。
週次依存更新チェックによるパッチリリースです。機能変更はありません。

ダウンロードしたzipを解凍し、`kasane.exe` をダブルクリックで起動します（同梱のffmpeg.exe / ffprobe.exeは同じフォルダに置いたままにしてください）。

## v0.11.2 の変更

- **Rustクレート更新（互換範囲内、Cargo.lock）**: async-trait 0.1.92→0.1.95、cc 1.15.0→1.16.0、clipboard-win 5.5.0→5.5.1、error-code 3.4.0→3.4.1、flate2 1.1.11→1.2.0、js-sys / web-sys 0.3.107→0.3.108、libc 0.2.191→0.2.192、ordered-stream 0.2.0→0.2.1、proc-macro2 1.0.107→1.0.113、pxfm 0.2.2→0.2.4、rustix 1.1.6→1.1.7、syn 3.0.10→3.0.12、thiserror / thiserror-impl 2.0.21→2.0.26、tokio 1.54.2→1.55.1、wasm-bindgen系 0.2.130→0.2.131（wasm-bindgen-futures 0.4.80→0.4.81）、webbrowser 1.2.8→1.2.9、zune-core 0.5.5→0.5.6、zune-jpeg 0.5.17→0.5.19（新規に adler32furious 0.1.2、sirocco 0.4.3 が間接依存に追加）
- **直接依存**: eframe/egui 0.29.1、gltf 1.4.1、tobj 4.0.5、stl_io 0.11.1、image 0.25.10、serde 1.0.230、serde_json 1.0.157、ab_glyph 0.2.33、fontdb 0.23.0、cpal 0.15.3、rfd 0.14.1 は互換更新なし。eframe/egui 0.38.1、cpal 0.18.2、rfd 0.18.0、fontdb 0.24.0 は破壊的更新のため見送り
- **同梱FFmpeg**: gyan.dev essentials **9.1** のまま（新リリースなし、バージョン＋sha256固定も変更なし）
- **GitHub Actions / ランナー**: actions/checkout v4、actions/upload-artifact v4、softprops/action-gh-release v2、dtolnay/rust-toolchain@stable、ubuntu-22.04 固定は変更なし

## 既知の制限

- レンダラーはCPU実装のため書き出しは重めです（プレビュー解像度1/2・1/4推奨）
- 押し出し輪郭はセル単位で階段状です
- 布はレイヤーローカル2.5Dメッシュで、他レイヤーとの衝突判定はありません
- ロトブラシは手塗りマット＋伝播で、自動境界追跡はありません
- FBX読み込みは非対応（GLBへ変換してください）
- Surface実機での操作感・QSV実エンコードは未検証（QSV失敗時はlibx264へ自動フォールバック）
