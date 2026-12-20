# Optional Microsoft Store artifacts

The CI workflow does **not** submit to Partner Center. Leave the `store_version` input empty for the website installers alone.

For Store packaging, put the actual finalized Rust desktop app manifest at `release/store/AppxManifest.xml` and the manifest's validated base logo assets under `release/store/Assets/`. Do not use the old C# project manifest unchanged. In particular:

- Preserve Partner Center's existing package name, publisher, and Application Id. The supplied previous manifest uses AnandhuVasudev.Winmozhi, CN=90FD2E70-7FC8-4AAC-9E2D-E6A67803C5B5, and App.
- Use the actual desktop EXE path `winmozhi-app.exe` and `Windows.FullTrustApplication` in the manifest supported by this script; retain the approved capabilities. Resolve all Visual Studio placeholders and generate a final resource configuration. The app's existing packaged startup behavior needs a separate integration test.
- Supply actual required assets and verified minimum OS/version. Do not copy an old C# generated resources.pri over the Rust runtime's PRI. This script doesn't generate PRI files; use unqualified validated logo assets or integrate your actual resource generation pipeline if you use resource qualifiers.
- Enter an upload version greater than the applicable currently published versions. Example 2.0.0.0 only if valid for your listing. CI sets the two manifests' version and native architecture, creates unsigned MSIX files with the installed Windows SDK, then bundles the matching packages. The store bundle is a separate Actions artifact, not a public GitHub Release download.
- Build and test installed MSIX updates on real x64 and ARM64 Windows (including permission to run full trust, startup, StoreContext checks, settings, typing, package activation, and upgrading the old C# package). Run Windows App Certification Kit and follow your current Partner Center submission workflow. MakeAppx output is not an .msixupload archive. Store signing is handled by the Store during submission; local sideload tests require appropriate signing/trust.
