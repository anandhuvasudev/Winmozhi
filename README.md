<div align="center">

<img src="assets/AppLogo.png" alt="WinMozhi logo" width="128"/>

# WinMozhi (വിൻമൊഴി)

### Manglish → Malayalam typing for Windows

Type Malayalam naturally in the apps you already use.

**Rebuilt in Rust. Native WinUI 3. Lightweight by design.**

[![Windows](https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4?style=for-the-badge&logo=windows&logoColor=white)](https://winmozhi.com/)
[![Rust](https://img.shields.io/badge/Rust-2024%20Edition-CE422B?style=for-the-badge&logo=rust&logoColor=white)](https://www.rust-lang.org/)
![WinUI 3](https://img.shields.io/badge/UI-WinUI%203-0078D4?style=for-the-badge)
![Architecture](https://img.shields.io/badge/Native-x64%20%7C%20ARM64-FF8C00?style=for-the-badge)
![License](https://img.shields.io/badge/License-Source--Available-purple?style=for-the-badge)

[![Microsoft Store](https://img.shields.io/badge/Get%20it%20from-Microsoft%20Store-0078D4?style=for-the-badge&logo=microsoft&logoColor=white)](https://apps.microsoft.com/detail/9PDWMRDZ3PB0)
[![Download](https://img.shields.io/badge/Download-Latest%20Release-238636?style=for-the-badge&logo=github&logoColor=white)](https://github.com/anandhuvasudev/Winmozhi/releases/latest)
[![Support](https://img.shields.io/badge/Support-WinMozhi-EA4C89?style=for-the-badge)](https://winmozhi.com/support.html)

**[Official website](https://winmozhi.com/) · [Downloads](#download) · [Features](#features) · [Build from source](#build-from-source)**

</div>

---

## About

WinMozhi is a free, source-available, system-wide Manglish-to-Malayalam transliteration application for Windows. Type Malayalam words using English letters and select Malayalam suggestions without switching to a traditional keyboard layout.

Version 2.0 replaces the original C#/.NET implementation with a native Rust application. It combines a modern WinUI 3 settings interface, Win32 input integration and a lightweight suggestion popup.

The Rust architecture is designed to reduce memory consumption, minimize unnecessary background work and keep typing responsive — from everyday messaging and documents to creative workflows.

## Features

| Feature | Description |
| --- | --- |
| ⚡ **Real-time transliteration** | Convert Manglish into Malayalam while typing in compatible Windows applications. |
| 📚 **Offline predictions** | Compact finite-state transducer (FST) indexes and an embedded Malayalam corpus; works without an internet connection. |
| 🌐 **Optional online suggestions** | Google Input Tools suggestions when the online engine is enabled. |
| 🧠 **Intelligent matching** | Phonetic matching, fuzzy search and personalized suggestions from local typing history. |
| 🔤 **Unicode, FML and ML** | Malayalam Unicode output and legacy font modes for DTP and design workflows. |
| 🎨 **Native interface** | WinUI 3 settings, adaptive light/dark themes and customizable suggestion popup colors and sizing. |
| 🪟 **System-wide integration** | Win32 keyboard hooks, caret-aware suggestions and system tray controls. |
| 🔒 **Privacy-focused** | No built-in telemetry; typing history and preferences are kept locally. |
| 💻 **Native architectures** | Dedicated x64 and ARM64 builds for Windows. |
| 🔄 **Store updates** | Access Microsoft Store update information from the system tray. |

### Type naturally

| Manglish | Malayalam |
| :--- | :--- |
| namaskaram | നമസ്കാരം |
| sukham / sugham | സുഖം |
| njan / njaan | ഞാൻ |
| malayalam | മലയാളം |
| nandi | നന്ദി |

## What's new in WinMozhi 2.0

- Completely ported from C#/.NET to Rust.
- Native WinUI 3 settings and refined popup appearance.
- More memory-efficient offline corpus representation and lazy initialization.
- Optimized background CPU usage and startup behavior.
- Improved text-field context handling and typing responsiveness.
- Adaptive text colors for light and dark themes.
- Microsoft Store update and voluntary support options in the tray.
- Removed built-in telemetry.
- Native x64 and ARM64 installers.

## Download

### Microsoft Store (recommended)

[**Get WinMozhi from the Microsoft Store**](https://apps.microsoft.com/detail/9PDWMRDZ3PB0)

Store installations receive updates through the Microsoft Store. The availability of the latest version depends on Store certification and rollout.

### Direct download

Download the latest published Windows installer from [GitHub Releases](https://github.com/anandhuvasudev/Winmozhi/releases/latest) or the [official website](https://winmozhi.com/).

| PC architecture | Installer |
| --- | --- |
| Intel / AMD (x64) | [Download x64 EXE](https://github.com/anandhuvasudev/Winmozhi/releases/latest/download/WinMozhi_Installer_win-x64.exe) |
| Windows on ARM (ARM64) | [Download ARM64 EXE](https://github.com/anandhuvasudev/Winmozhi/releases/latest/download/WinMozhi_Installer_win-arm64.exe) |

These are self-contained Inno Setup installers for the Rust release. You do not need the .NET 10 runtime. If Windows displays a warning for an unsigned direct-download installer, verify its source before installing; the Microsoft Store is the recommended alternative.

## How to use

1. Launch WinMozhi and look for its icon in the Windows notification area.
2. Open a compatible application and start typing Manglish.
3. Choose a Malayalam suggestion using the arrow keys.
4. Press Space or Enter to accept the selected suggestion.
5. Use <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>M</kbd> to toggle Malayalam transliteration.

Right-click the tray icon to open settings, check for Store updates, support the project or quit.

## Architecture

WinMozhi uses a modular Cargo workspace:

```text
Winmozhi/
├── assets/                 # Application icons and offline corpus
├── crates/
│   ├── winmozhi-app/        # WinUI 3 settings, tray and orchestration
│   ├── winmozhi-core/       # Transliteration, FST search and history
│   ├── winmozhi-hooks/      # Win32 input and context handling
│   └── winmozhi-popup/      # Native suggestion popup and rendering
├── release/                # MSIX and Inno Setup packaging
├── .github/workflows/       # Native Windows CI/CD
├── Cargo.toml
└── Cargo.lock
```

| Technology | Purpose |
| --- | --- |
| Rust (2024 edition) | Core application and transliteration |
| windows-rs / Windows Reactor | Windows APIs and native WinUI 3 integration |
| FST / Postcard | Compact offline dictionary and serialized corpus |
| redb | Local persistent learned-word storage |
| Win32 | Keyboard hooks, text input and native popup |
| Inno Setup / MakeAppx | EXE installers and Microsoft Store packages |

## Build from source

### Prerequisites

- Windows with Visual Studio Build Tools and the Desktop development with C++ workload.
- Rust stable (MSVC toolchain) and Cargo, installed through [rustup](https://rustup.rs/).
- Windows SDK and the relevant x64 or ARM64 MSVC build components.
- LLVM/Clang (`clang-cl`) for ARM64 native dependencies, available in PATH.
- Inno Setup 6.3+ for EXE packaging; Windows SDK MakeAppx for Store packaging.

### Build and test

Open Developer PowerShell and run:

```powershell
git clone https://github.com/anandhuvasudev/Winmozhi.git
cd Winmozhi

cargo test --locked --release --workspace
cargo build --locked --release -p winmozhi-app
.\target\release\winmozhi-app.exe
```

To build for a specific architecture:

```powershell
rustup target add x86_64-pc-windows-msvc aarch64-pc-windows-msvc

# x64
cargo build --locked --release -p winmozhi-app --target x86_64-pc-windows-msvc

# ARM64 (with the required native build tools)
$env:CC_aarch64_pc_windows_msvc = "clang-cl"
$env:CXX_aarch64_pc_windows_msvc = "clang-cl"
cargo build --locked --release -p winmozhi-app --target aarch64-pc-windows-msvc
```

### Release packaging

The [GitHub Actions workflow](https://github.com/anandhuvasudev/Winmozhi/actions/workflows/build-installers.yml) runs native x64 and ARM64 builds, tests the workspace, stages architecture-matched runtime files and generates standalone EXE installers. Microsoft Store packaging is optional.

Maintainers can build the Store package locally with the approved Store identity and logo assets:

```powershell
.\build-store-clean.ps1 -StoreVersion 2.0.0.0
```

Use a version newer than the currently published Store package for subsequent submissions. See [release checklist](release/RELEASE_CHECKLIST.md) and [Store packaging instructions](release/store/README.md). Keep generated installers, packages, target directories and local diagnostic logs out of Git.

## Privacy

WinMozhi does not include usage telemetry. Offline transliteration runs locally, and learned words can be cleared in settings.

When the optional online engine is enabled, Manglish queries are sent to the online suggestion provider. Disable it for offline-only transliteration. Microsoft Store update checks use the Store service for packaged installations.

## Support WinMozhi ❤️

WinMozhi is independently developed and maintained by Anandhu Vasudev for the Malayalam community. Keeping the project available takes time and money — including hosting, domain renewals, testing and ongoing development.

If WinMozhi makes your daily work easier, please consider a **voluntary contribution**. No donation is required to download or use the application.

**[Support WinMozhi](https://winmozhi.com/support.html)**

## Feedback and contributions

- Report reproducible bugs, typing issues and suggestions through [GitHub Issues](https://github.com/anandhuvasudev/Winmozhi/issues).
- Include the Windows version, processor architecture, WinMozhi version and steps to reproduce an issue.
- Contact the maintainer before submitting code, dictionary changes or other contributions that require permission under the license below.

The previous C# implementation is retained in the repository history. The Rust version is the active implementation.

## License, copyright and trademark

**Source-Available License (All Rights Reserved)**  
Copyright © 2026 Anandhu Vasudev

WinMozhi™ and its Malayalam branding are the author's trademarks. The source code is publicly available for transparency, educational purposes and personal inspection. It is **not** licensed under a permissive open-source license.

**Permitted use**

- View and inspect the source code.
- Compile the software from source for personal, non-commercial use.

**Restrictions**

- Do not copy, modify, redistribute, sublicense or sell copies of this software, its source code or any part of it without explicit permission.
- Do not create derivative works, modified versions, clones or competing software based on this repository without explicit permission.
- Do not use the WinMozhi name, Malayalam branding, logo or related visual assets in another project without explicit written permission.

By accessing this repository, you agree to these terms. For commercial licensing inquiries or special permissions, contact the author.

---

<div align="center">

**Made with ❤️ for the Malayalam community.**

[winmozhi.com](https://winmozhi.com/)

</div>
