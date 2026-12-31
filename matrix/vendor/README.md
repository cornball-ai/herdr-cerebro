# Vendored components

These three crates keep their registry versions and Apache 2.0 notices.
The workspace selects the local copies through Cargo patches.

## GPUI Component 0.11.0

Cerebro makes two changes to [gpui-component](https://crates.io/crates/gpui-component/0.11.0).

- `src/text/mod.rs` makes `base_text_view_style` public.
- `src/tooltip.rs` chooses tooltip colors from the hosted panel's appearance.

## WebRTC playback volume

Cerebro carries Twayblade's remote playback changes to
[libwebrtc 0.4.0](https://crates.io/crates/libwebrtc/0.4.0) and
[webrtc-sys 0.3.53](https://crates.io/crates/webrtc-sys/0.3.53).

The two Rust audio track modules in libwebrtc pass the requested volume
to the CXX binding in webrtc-sys. The C++ setter checks that the value is
finite and between 0 and 2 before calling `AudioTrackInterface::SetVolume`.
Only remote playout changes. Remove these patches when the upstream Rust
SDK exposes the same control.

## WebRTC video

Cerebro omits LiveKit's NVIDIA sample backend, its driver loaders and its
benchmark. The upstream build detects CUDA headers and compiles SDK sample
files that have separate redistribution terms. Installing CUDA on a build
machine must not change the code we ship. Keep the exclusions when updating
webrtc-sys. The Jetson and VA-API code paths are independent of this change.

On Linux the binding also tracks replacement SDKs. See
[WebRTC sources and relinking](../../docs/webrtc-linux.md) for the pinned
Linux build, the patch set and the archive replacement check.
cornball.ai modified the Linux SDK build script to disable proprietary
codecs, H.264 and H.265, use Chromium branding and limit parallel jobs.
