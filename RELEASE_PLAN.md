# Release plan

Where Cinder stands for a public release, and what's left. The beta (full GitHub releases; Cinder's updater never
offers one marked as a pre-release) needs nothing more from this list.

## Before a public release

1. **GitHub repository and app ID.** Push to GitHub, let CI build, and change `APP_ID` in `src/settings.rs` (and
   the matching `AppUserModelID` in `packaging/windows/cinder.iss`) from `io.github.cinder_app.Cinder` to
   `io.github.<your-github-name>.Cinder`. Flathub requires the ID to match a domain or code-hosting account you
   control. Changing it later moves Linux settings folders, so do it before the first public build.
2. **Windows code signing.** Unsigned installers get a SmartScreen warning ("Windows protected your PC") until
   enough people download them. Options: Azure Trusted Signing (about $10 a month, needs an identity check), or
   SignPath's free plan for open-source projects. Sign `cinder.exe` and the setup program in the `windows` CI job.
   Beta 0.20.0's updater checks GitHub's checksums, which don't help if the GitHub account itself is taken over. Sign
   the release files with a key kept off GitHub as well (minisign or similar) and have `src/update.rs` require it.
3. **Third-party licenses.** The binaries include many Rust crates (MIT, Apache-2.0 and similar licenses that
   ask for their notices to ship with binaries). Generate a `THIRD-PARTY-LICENSES.html` with `cargo about` in
   CI and add it to both packages. The Geist font license is already included.
4. **Test on real hardware the project hasn't run on** (see SUPPORT_MATRIX.md): at least one NVIDIA card,
   one Ryzen CPU and one Intel GPU on both Linux and Windows, and a Windows PC with a real graphics card.

## Linux app stores

- **Flathub** is where Linux "app store" users (GNOME Software, KDE Discover, the SteamOS Discover store) get apps.
  Cinder's monitoring works in a Flatpak with `--filesystem=/sys:ro` style access to hwmon and DRM, but two
  things need work:
  - The background service (tuning, fan control, CPU power) installs a root helper through pkexec. Flatpak
    apps can't do that. Options: offer the service as a separate download, or run setup through
    `flatpak-spawn --host` (Flathub reviewers may refuse this). Simplest first step: ship the Flatpak as a
    monitor only, with tuning shown as "needs the full version".
  - The in-game overlay talks to MangoHud on the host; check it works from the sandbox.
  - Needs: an AppStream metainfo file with screenshots, the Flatpak manifest with vendored crates
    (`flatpak-cargo-generator`), and a Flathub submission pull request.
- **AppImage** is an easy extra download for people who want one file; the tarball covers the same need today.

## Windows app stores

- **winget**: submit a manifest pointing at the GitHub release's setup program (per-user install is supported).
- **Microsoft Store**: needs an MSIX package and a developer account (one-time fee). Signing is handled by the
  Store.

## Features that would make Windows match Linux

- **CPU temperature and power.** Windows only shares these through a kernel driver. PawnIO (signed, used by
  LibreHardwareMonitor) is the current safe option. It needs an administrator install, so it would be an
  optional extra like the Linux background service.
- **Fan control and tuning.** AMD graphics tuning through ADLX is in beta.8 (experimental; one tester's
  RX 7800 XT took a tune, see SUPPORT_MATRIX.md). NVIDIA tuning is in beta.18 (alpha, through NVML and a
  background task; no card has run it yet). Intel would go through its IGCL library. Motherboard fans need the same kernel driver as CPU temperatures.
- **In-game overlay.** Beta 0.19.1 has a desktop overlay window (src/hud.rs); Beta 0.19.2 counts FPS from
  Windows' event trace (src/fps.rs). Exclusive fullscreen would need a Direct3D/Vulkan hook (like RTSS). Large job.
- **Processor tuning.** Beta 0.20.0 sets boost and a maximum clock through the power plan and tells P-cores from
  E-cores (neither has run on a real hybrid Windows PC yet). Power limits, core voltage and what is holding the
  processor back need the same kernel driver as CPU temperatures; with it, processor stress tests could also stop
  for heat on Windows.

## Linux extras

- Intel graphics card tuning (power limit, clock offsets, fans) through the xe/i915 driver. NVIDIA tuning is in
  beta.18 (alpha, through NVML; no card has run it yet).
