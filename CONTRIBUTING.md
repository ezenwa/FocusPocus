# Contributing to FocusPocus

Thanks for helping improve FocusPocus.

## Workflow

1. Fork the repository and create a focused branch.
2. Keep changes small and avoid committing generated output from `target`, `bin`, `obj`, `publish`, or `dist`. Follow the repository layout documented in the README.
3. Build both projects before opening a pull request:

```powershell
dotnet build .\src\FocusPocus.UI\FocusPocus.UI.csproj -c Release
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --release -p focuspocus-engine
```

4. Test the WinUI interface, tray behavior, global shortcuts, overlay behavior, and Spanish/English text when relevant.
5. Explain the user-facing impact and verification performed in the pull request.

## Style

- Follow the existing C# and XAML conventions.
- Format Rust with rustfmt. Keep Win32 callbacks short; rendering, settings writes, and accessibility calls must run outside input hook callbacks.
- Build distribution packages with `scripts/build.ps1`: the setup and uninstaller are Rust binaries. No Inno Setup dependency is permitted.
- Keep settings backward compatible and merge edits under `Local\FocusPocus.Settings.v2` in both languages. Never log captured input.
- Preserve the two-process architecture.
- Keep UI text available in Spanish and English.
- Avoid adding telemetry or network requests unrelated to explicit user actions.
