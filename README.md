<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Eject: Inspect external drives and remove them safely"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Eject</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/Eject/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/Eject/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/Eject/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/Eject/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>
<p align="center"><a href="#windows-downloads">Install</a> &middot; <a href="#using-eject">Using Eject</a> &middot; <a href="#privacy-and-build">Build</a> &middot; <a href="https://github.com/rusty-win-tools/Eject/blob/main/docs/images/icon.ico?raw=true">Windows icon</a></p>

Inspect removable storage and ask Windows to safely remove a physical device.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/Eject/releases/latest/download/Eject-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/Eject/releases/latest/download/Eject-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/Eject/releases/latest/download/Eject-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/Eject/releases/latest/download/Eject-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Eject** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `Eject.exe`. Keep `rusty-eject-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`Eject.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\Eject-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/Eject/releases/latest/download/SHA256SUMS.txt) from the same release.

## Using Eject

1. Select a device under **Drives**. The list refreshes about every six seconds; press `F5` to refresh now. Check the disk number, connection, size, all mount points, filesystem labels, free space and hardware mapping. Right-click a row to copy device details. `Ctrl+B` toggles the sidebar.
2. **Activity** shows disk-wide read/write rates, recent samples and the current I/O queue, including other partitions. Save your work, finish transfers and close open files. Wait for three continuous seconds without transfers or queued I/O.
3. Choose **Safely remove…** or press `Ctrl+E` to review the device. Removal disconnects **all volumes on that physical device**. Cancel with `Esc`, or choose **Confirm safe removal** to make a single request.
4. **Keep the device connected until Windows approves removal.** Idle does not mean that files are closed or writes have been flushed. If Windows refuses, Eject shows the reason, including the application, service, driver or instance name when supplied. Address the issue and try again.

## Safeguards and limits

- The local Windows Storage Management provider supplies physical disks and partitions. Eject checks device numbers, storage descriptors and volume extents, and resolves the Plug and Play instance using Configuration Manager. It excludes known system and boot disks and never offers removal based on a drive letter or hotplug flag alone.
- Eligible targets are dedicated removable USB storage devices (including USB disks reporting fixed media), detachable SD/MMC media and supported IEEE 1394 disks. Internal transports, composite or multi-disk USB devices, docks, ambiguous layouts and devices without a verified removable target are excluded or **monitor only**. Some external enclosures, dynamic disks, virtual disks and card readers may not appear or support removal.
- Local WMI physical disk counters are sampled roughly once per second. Missing, reset or stale counters block removal until a new idle interval is observed. Filesystem information may be unavailable on locked or unformatted volumes. If the Windows storage provider is inaccessible, there is no removal fallback.
- Confirmation triggers a fresh inventory and activity check. Eject rechecks the disk and target IDs, arrival times, partition layout and mount points before requesting `CM_Request_Device_EjectW`. It never forces a dismount, stops processes, overrides a veto or automatically retries. For unsupported devices use Windows **Safely Remove Hardware**.

## App updates

**App updates > Check for updates** compares this copy with the latest stable release on GitHub.
Turn on **Check automatically** for daily checks while the app is open and an in-app notice for each new version.
Checks are optional and off by default. They request only this app's public release address, never upload
your files or install anything. Check preferences and results are saved locally.

## Worksets and offline guide

Open **Worksets** from the sidebar or press **Ctrl+Alt+J**. Search page names,
saved worksets and the built-in guide. Press Enter to open the first matching page.
Choose **Build**, add pages in the order you use them, rearrange the steps and
save a named workset. Reopen it under **Saved** and choose a step to go there.
Press **Ctrl+Alt+J** again to pick up at the next step. A step changes the view;
it never automatically runs a command. Up to 24 worksets are stored locally in
`worksets.txt` alongside appearance settings.

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\Eject.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyEject.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `Eject.exe` in the build output. Keep `rusty-eject-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Privacy and build

No cloud service, telemetry or other Rusty app is required. Disk metadata and samples stay in memory. Device and volume queries are local; Eject does not scan user files. Appearance settings and a single-instance lock are stored in `%LOCALAPPDATA%\Rusty\Eject.WinUI`. Clipboard copies are explicit.

Use stable Rust with the Windows MSVC toolchain, Visual Studio C++ build tools and the Windows SDK. The egui/eframe shell is vendored in `ui`. The app uses `wmi` and `serde` for local queries, `windows-sys` for device APIs and `anyhow` for diagnostics.

```powershell
cargo test --locked
.\release.ps1
```

Tests exercise disk eligibility, rates, busy and unknown states, stale confirmations and veto messages. **Real removal is compiled out of test binaries.** The optional `cargo test --locked live_read_only_mapping_and_counters -- --ignored` check reads local Windows disk, partition, filesystem, Plug and Play and counter data without modifying devices. Use `.\release.ps1 -Architecture arm64` with the matching target and MSVC tools for ARM64.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.
