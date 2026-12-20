# Winmozhi Rust release gate (x64 + ARM64)

**Do not publish until the unexpected idle exit is resolved.** The supplied latest 180-second run ended by itself after 14 samples. The maximum working set was 134.23 MiB, private memory 92 MiB, and handles/threads 963/26. This is an incomplete run, not a successful idle benchmark. A memory increase is not proof of the cause of an exit.

## Local diagnosis

Quit all Winmozhi instances, then from the Rust project run:

```powershell
cargo build --locked --release -p winmozhi-app
$app = Start-Process .\target\release\winmozhi-app.exe -ArgumentList '--background' -PassThru
.\measure-memory.ps1 -ProcessId $app.Id -Stage cold-idle -Seconds 180 -IntervalMilliseconds 500 -CsvPath idle.csv -BaselineModulesCsvPath baseline-modules.csv -PeakModulesCsvPath peak-modules.csv -ModulesCsvPath final-modules.csv -ExitDiagnosticsPath exit-diagnostics.json
Get-Content "$env:LOCALAPPDATA\Winmozhi\Logs\lifecycle.log" -Tail 30 -ErrorAction SilentlyContinue
Get-Content "$env:LOCALAPPDATA\Winmozhi\Logs\crash.log" -Tail 30 -ErrorAction SilentlyContinue
```

The diagnostics distinguish a clean App loop return (and whether Quit was requested), Rust panic, native Windows crash (if logged by Windows), and an incomplete benchmark. Event records can arrive late; if the app still closes, query Application events 1000/1001/1002 from Event Viewer afterward. Baseline and peak DLL inventories provide clues, not a private-memory allocation accounting. Inspect locally before sharing; Windows event records and DLL paths may contain local usernames. The app lifecycle/crash logs are local only and bounded; no reporting endpoint, tracking ID or telemetry is introduced.

Repeat cold idle twice, then leave the tray resident at least 30 minutes. Check that the tray still works after each run. Verify Settings closed/opened repeatedly, startup after reboot, duplicate launch, Exit, sleep/resume, Explorer restart, quick typing, fast commits and backspace, two same-window text fields, Tab/Shift+Tab, normal and dark themes, high DPI, FML/ML modes, history persistence and clear, online suggestions with slow/offline network, and accessibility providers (including password and selected text). Compare the previous EXE on the same system. The lazy learned DB avoids opening the cache before actual use; test latency on the first word and with a large learned history.

## Native builds

On Windows with Visual Studio C++ desktop development tools, both x64 and ARM64 MSVC linker/toolchain components, Windows SDK and Rust configured, quit Winmozhi and from the Rust root run:

```powershell
.\prepare-release.ps1
```

This tests the current host, builds both Rust MSVC targets using the checked-in Cargo.lock, verifies each EXE's PE machine architecture, and writes its SHA-256 and output directory into release-build-report.json. It is not a Windows runtime or signing test. On physical ARM64 Windows, test the ARM64 application and run the matching native Rust tests; do not count x64 emulation as an ARM64 smoke test. Do not skip tests for a production release.

## Microsoft Store

The old WinUI/C# manifest from the supplied export identifies the published app:

- Package identity: `AnandhuVasudev.Winmozhi`
- Publisher: `CN=90FD2E70-7FC8-4AAC-9E2D-E6A67803C5B5`
- Application Id: `App`
- Previous manifest shown in export: `1.0.5.0` (not necessarily the latest Store version).

Use the current Partner Center package identity/association as authority; retain name, publisher and application ID, plus existing approved capabilities. Choose a new MSIX version higher than every currently published applicable version, using Store versioning rules. The Rust Cargo version remains 2.0.0 unless deliberately changed. Do not reuse a prior Store version. Existing C# project tokens (`$targetnametoken$`, `$targetentrypoint$`, `x-generate`) must be resolved by packaging tooling or replaced by a validated desktop app manifest; do not copy the old C# manifest verbatim into the Rust package.

For the Rust full-trust desktop executable, point the manifest executable at the actual relative Rust EXE path in the package and use the appropriate desktop entry point (typically `Windows.FullTrustApplication`), set the matching processor architecture, retain the Store logos and required resources, and verify authored OS minimum against the actual Windows App SDK/runtime target on Windows 10 and 11. The original manifest's OS minimum is not proof the new runtime works there.

Use your existing architecture-specific packaging/staging scripts to include the complete self-contained runtime generated for that architecture, resources/PRI and existing app assets, not just winmozhi-app.exe. Never mix x64 and ARM64 runtime DLLs. Build two MSIX packages with matching identity/version and distinct architectures. Run Windows App Certification Kit and test clean install plus upgrade from the existing Store release on both architectures, including package identity, Store update prompt, and startup-after-reboot (packaged startup may require separate StartupTask manifest support). No auto-start manifest or old storage migration is invented in this overlay; check these in the actual packaging project.

Use the same packaging format as your existing Partner Center pipeline. If using a bundle, build the x64 and ARM64 MSIX packages, then bundle only those matching packages in a clean directory via SDK MakeAppx. A Store upload archive is generated by your existing packaging workflow; do not rename an MSIX file to .msixupload. Follow Partner Center for signing/submission. Do not publish or replace Store listings until certification and owner review.

## Website

Use the existing Inno Setup script and preserve its installer AppId, install scope/path, upgrade/uninstall behavior, and shortcuts. Include the complete self-contained runtime per architecture. Inno Setup's architecture restrictions should select ARM64 for the ARM64 installer and prevent accidental installation of the x64 payload on ARM64 if a native installer is offered. Confirm your installed Inno Setup version supports these directives.

The current website already points to these exact GitHub release asset names:

- `WinMozhi_Installer_win-x64.exe`
- `WinMozhi_Installer_win-arm64.exe`

Keep those names, test both installers and upgrades on clean VMs/devices, verify hashes and sign according to your distribution process. Make a draft release first, verify both files, then publish after approval. The website uses the stable latest-release download URLs, so no site link change is necessary if the asset names stay identical. Test optional UPI/free-download prompt and both buttons before deployment. No payment, website deployment, GitHub release, or Store submission has been performed.

## References

- Windows Reactor: https://docs.rs/windows-reactor/latest/windows_reactor/struct.ApplicationView.html
- MSIX packaging: https://learn.microsoft.com/en-us/windows/uwp/packaging/create-app-package-with-makeappx-tool
- Bundling: https://learn.microsoft.com/en-us/windows/msix/packaging-tool/bundle-msix-packages
- Inno Setup architecture selection: https://jrsoftware.org/inno-setup/documentation/topic_setup_architecturesallowed.htm


## GitHub Actions replacement for the former .NET workflow

From the supplied existing Inno Setup workflow, this overlay includes `.github/workflows/build-installers.yml`, `release/Winmozhi.iss`, `release/stage-runtime.ps1`, and optional `release/pack-store.ps1`. Apply all of these files at the Rust repository root (the directory containing Cargo.toml, Cargo.lock, assets and crates). If Rust lives in a subdirectory of the actual Git repository, adjust checkout-relative paths and working directory before use. Replace/disable the old .NET workflow, and commit Cargo.lock and all required corpus/icon source assets. The workflow runs on native x64 Windows Server 2025 and native ARM64 Windows 11 runners, executes both targets' Rust tests, stages complete private Windows App SDK runtime files, and verifies the native PE EXE and key runtime DLL machine types. ARM64 hosted runner availability depends on the repository/organization plan; if unavailable, use an authorized native ARM64 runner. No GUI smoke test is inferred from Cargo tests.

Website installer names stay exactly `WinMozhi_Installer_win-x64.exe` and `WinMozhi_Installer_win-arm64.exe`. The older workflow's default Inno AppId was its AppName, Winmozhi; this is now explicit. Install scope/group/root and optional desktop shortcut are preserved. The new runtime is placed under the dedicated `{app}\rust` subdirectory to avoid old .NET runtime DLL collisions; the installer retires the old exact Winmozhi.UI.exe entry point, leaving existing data and other old files intact. It migrates the enabled legacy per-user registry autorun only if it matches this installation's exact old quoted EXE command. Quit old/new Winmozhi before upgrading or uninstalling. Test in-place upgrade, preserved settings and startup, shortcut paths, and uninstall before publication. The old .NET history DB format is not converted in this workflow.

ZIPs are now named `Winmozhi-Portable-win-x64.zip` and `Winmozhi-Portable-win-arm64.zip`. The legacy auto-updater ZIP names intentionally are not published, as the new Rust runtime is incompatible with the .NET updater contract and Store update checks do not consume those files. Portable ZIPs are separate from website installers.

Run **Build Winmozhi Rust Installers** manually with create_release_draft unchecked and Store version blank for a build-only test. Artifacts are retained for 14 days. When and only when the crash/idle and upgrade checks pass, optionally request a release draft (assets use the exact Cargo app version and SHA-256; existing release/tag is not overwritten). Publish manually after reviewing the two installers; only then does the website's latest-release URL resolve to the new version. No code signing credentials are configured, so website artifacts are unsigned unless your actual signing workflow is integrated. Use a signed production installer if your distribution policy requires it.

For MSIX builds, follow `release/store/README.md`, verify the supplied 2.0.0.0 manifest, and supply the actual logo assets before entering the approved Store version. For a local isolated clean build run `.\build-store-clean.ps1 -StoreVersion 2.0.0.0` from the Rust root. The GitHub build runs native tests for both architectures. The workflow generates unsigned architecture-specific MSIX and a bundle artifact, not an .msixupload or Partner Center submission. Use Store tools to certify, sign/test locally as appropriate, then submit manually.
