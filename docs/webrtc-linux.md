# Rebuild WebRTC and relink Cerebro on Linux x86-64

The Matrix build links `libwebrtc.a` into `cerebro`. For a Linux release,
[build the SDK from source](#build-a-replacement-from-source) first.
The supplied recipe sets `proprietary_codecs=false`, selects Chromium
branding and disables H.264 and H.265. Calls support Opus and VP8. The media
worker uses system libmpv independently for attachment playback.

## Replace the SDK

Use the [Linux build prerequisites](../BUILD.md#build-the-linux-bundle) and run these commands
from the Cerebro source root. Point `LK_CUSTOM_WEBRTC` at the directory
containing `include/`, `lib/libwebrtc.a`, `webrtc.ninja`,
`desktop_capture.ninja`, `args.gn` and `LICENSE.md`. Keep the headers, configuration,
library and notices from the same build. The headers include Chromium's
libc++ and libc++abi.

```sh
export LK_CUSTOM_WEBRTC="$HOME/webrtc-build/linux-x64-release"
export CARGO_TARGET_DIR="$(mktemp -d)"
bash app/scripts/build-linux.sh both
sh app/scripts/package-linux.sh "$HOME/cerebro-relinked"
```

Use a new package directory. Substitute `matrix` for `both` to omit Agent
Chat. The build records checksums of the unstripped binary and SDK in
`$CARGO_TARGET_DIR/release/cerebro.webrtc.sha256`. Packaging checks these
before copying `WebRTC-NOTICES` and writes the SDK checksums beside it.
The last comment identifies the sorted list of header paths and hashes.
To compare a local SDK with a package, run the following from Cerebro.

```sh
bash app/scripts/webrtc-inputs.sh "$LK_CUSTOM_WEBRTC" |
    cmp - "$HOME/cerebro-relinked/WebRTC-SHA256SUMS"
```

This checks the exact SDK used for a package. Rebuilding from source can
change the first line because the library stores objects in filesystem
order. Compare the remaining lines separately if the archive hash differs.

The three release links run separately from CI. To test them, run
`bash app/checks/relink.sh` with `LK_CUSTOM_WEBRTC`
set to the reference SDK. The check uses GNU binutils, its own Cargo target
and a private archive copy. It adds a symbol to a linked object, verifies
that the binary gained it, restores the archive at the same path and checks
that the symbol disappeared. It also tries to package a mismatched notice.

## Build a replacement from source

The SDK build downloads several gigabytes of source and tools. Use a
dedicated Linux x86-64 build environment with Git, Bash, Python 3,
standard C/C++ build tools, Ninja, pkg-config, cpio and a JDK, plus the
Linux desktop development packages in the README. The upstream scripts
expect a new directory outside Cerebro without spaces in its path.

```sh
bash app/scripts/rebuild-webrtc-linux.sh "$HOME/webrtc-build"
```

The script checks the upstream commit and `DEPS` digest, records the
checkout in `revisions.txt` and runs LiveKit's `build_linux.sh`. This
applies the 10 Linux patches under
[libwebrtc](../matrix/vendor/webrtc-sys-0.3.53/libwebrtc/), builds the SDK,
prefixes BoringSSL symbols, and generates the notices. For a
modified build, edit the checked-out sources under `$HOME/webrtc-build/src`
and rerun the build there from its parent directory. Use a fresh build
directory when changing codecs. The assembler includes all object files
under the output tree, including any left over from a previous build.

```sh
(
    cd "$HOME/webrtc-build"
    DEPOT_TOOLS_UPDATE=0 bash build_linux.sh --arch x64 --profile release
)
```

Then follow the SDK replacement instructions above. Keep your source
changes, the build recipe and the new SDK's notices together.

## Reference inputs

- [LiveKit SDK release](https://github.com/livekit/rust-sdks/releases/tag/webrtc-a6e4448)
  and [Linux recipe](https://github.com/livekit/rust-sdks/tree/ae1248c55a7c42d5f0abc403f87a3b35e1ef3bb6/webrtc-sys/libwebrtc).
- [WebRTC source](https://github.com/livekit/libwebrtc/commit/a6e44487fb2a1bf9d6e741fe25cb21d21d478215)
  and [dependency pins](https://github.com/livekit/libwebrtc/blob/a6e44487fb2a1bf9d6e741fe25cb21d21d478215/DEPS).
  Chromium FFmpeg is `ad41607c61898cf7150e0fb20fe4bbabd44922a3`.
- LiveKit used a moving branch and fetched current depot_tools. The
  replacement recipe pins both using the release revision and the tools
  listed in `DEPS`. In our earlier rebuild of the upstream configuration,
  all 3,686 archive members matched
  by name and SHA-256, including duplicate names. The order of the objects
  differed, which changed the archive hash. A release built with libva
  development files present can also include a VA-API encoder in the Rust
  binding. The reference build used no libva headers.

The following SHA-256 hashes identify the original upstream Linux x64 SDK.
For dev82 and later, use the release's `WebRTC-SHA256SUMS` instead.

```text
f132b5744dc5b3d0a4a5cf5e06b8331a0a71fc955e73901cacb9f0ca027031fa  webrtc-linux-x64-release.zip
538c526a1e160456d1be12c6c89e7750e8cee7e34cea52de48405958f1632b72  lib/libwebrtc.a
aac54009d70c0630f8f656a3041b14cf608e4865fa10524e0017d4f797977bb7  args.gn
d9bec96179757b639f1db9bf8b607b66ab27756b3827e03eaec87c6dc5958723  LICENSE.md
```
