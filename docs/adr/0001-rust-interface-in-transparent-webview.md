# Write the interface in Rust inside the transparent Tauri webview

Reel's application code and interface must be Rust, so we replaced the React interface with Yew compiled to WebAssembly and kept the transparent Tauri window over mpv. Replacing Tauri with native Rust widgets would have removed the webview, but required new video embedding, window lifecycle, layout, text rendering, and accessibility work, with more playback risk and more effort to match the existing design. The webview, plain CSS, and a small JavaScript binding to Tauri's APIs therefore stay.
