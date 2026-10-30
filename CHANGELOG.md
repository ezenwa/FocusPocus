# Changelog

All notable changes to FocusPocus are documented here.

## [Unreleased]

## [2.2.0] - 2026-10-30

### Changed

- Organized Rust crates under `crates/engine` and `crates/setup`, shared Windows resources under `assets`, and build automation under `scripts`.
- Removed the retired WPF engine, duplicate artwork, and obsolete local build outputs.
- Replaced the WPF background engine with native Rust and GPU-composited Direct2D graphics, retaining the WinUI settings interface.
- Replaced the Inno Setup pipeline with one self-contained Rust installer and a Rust uninstaller, installed per-user without administrator privileges.
- Bundled the .NET and Windows App SDK runtimes in the installer.
- Replaced periodic configuration/process polling with change notifications and foreground events.
- Moved input hooks to a dedicated thread and stopped scheduling frames while effects are idle.
- Added cross-process settings locking and field-level merging to preserve concurrent edits and unknown JSON properties.
- Added UI Automation password-field checks with a conservative fallback.

### Added

- Tests for legacy settings, hotkey aliases, concurrent edits, archive traversal, upgrades, and user-file preservation during uninstall.
- GPU smoke test and isolated installer verification script.

## [2.1.1] - 2026-08-14

### Added

- Optimized animated usage preview in the project documentation.
- Restore-defaults action in the behavior settings.
- Checked tray-menu controls for spotlight, clicks, and keystrokes.
- Compact click-only indicator when the spotlight is disabled.
- Dedicated 64 px click-only window, isolated from the full-screen spotlight overlay.

### Fixed

- Settings now stay synchronized between the WinUI interface, tray menu, engine, and global shortcuts.
- Settings writes are atomic to prevent partial reads while both processes are running.
- Upgrades no longer reuse the legacy installation directory name.
- The dimming layer is forcibly collapsed during click-only mode, including after spotlight fade animations.
- The keystroke-only overlay excludes the Windows taskbar, while the isolated click indicator remains visible over it.

## [2.1.0] - 2026-08-13

### Added

- Built-in GitHub Releases update checker.
- Public project documentation, preview gallery, CI, and release automation.

### Changed

- Migrated the settings interface to native WinUI 3.
- Refined responsive layout, bilingual text, brand presentation, and Windows 11 styling.
- Windows startup now launches only the tray engine.

### Existing capabilities

- Spotlight size up to 800 px with 10% shortcut steps.
- Overlay opacity shortcuts and a native color picker.
- Click and keystroke visualization, including shortcuts-only mode.
- Smooth multi-monitor overlay transitions.
