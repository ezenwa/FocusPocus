use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Cursor},
    os::windows::process::CommandExt,
    path::{Component, Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    core::{w, BOOL, PCWSTR, PWSTR},
    Win32::{
        Foundation::*,
        System::{Com::*, Diagnostics::ToolHelp::*, Registry::*, Threading::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const RECORD: &str = ".focuspocus-install.json";
const LEGACY_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{B6CF717A-A55A-45DC-A247-292411293858}_is1";
const UNINSTALL_KEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\FocusPocus.Native";
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}
fn pc(text: &[u16]) -> PCWSTR {
    PCWSTR(text.as_ptr())
}
fn message(text: &str, flags: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    unsafe { MessageBoxW(None, pc(&wide(text)), w!("FocusPocus"), flags) }
}

#[derive(Default)]
struct Options {
    target: Option<PathBuf>,
    silent: bool,
    no_launch: bool,
    no_registration: bool,
    uninstall: bool,
    cleanup: bool,
    parent: Option<u32>,
}
impl Options {
    fn parse() -> Result<Self> {
        let mut options = Self::default();
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--target" => {
                    options.target = Some(PathBuf::from(
                        args.next().context("--target needs a directory")?,
                    ))
                }
                "--silent" => options.silent = true,
                "--no-launch" => options.no_launch = true,
                "--no-registration" => options.no_registration = true,
                "--uninstall" => options.uninstall = true,
                "--cleanup" => options.cleanup = true,
                "--parent" => {
                    options.parent = Some(
                        args.next()
                            .context("--parent needs a process id")?
                            .parse()?,
                    )
                }
                _ => bail!("Unknown option: {arg}"),
            }
        }
        Ok(options)
    }
}

#[derive(Serialize, Deserialize)]
struct InstallRecord {
    product: String,
    version: String,
    id: String,
    files: Vec<String>,
    registered: bool,
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
struct SetupLock(Handle);
impl Drop for SetupLock {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0 .0);
        }
    }
}
fn setup_lock() -> Result<SetupLock> {
    unsafe {
        let h = CreateMutexW(None, false, w!("Local\\FocusPocus.Setup"))?;
        let wait = WaitForSingleObject(h, 0);
        if wait != WAIT_OBJECT_0 && wait != WAIT_ABANDONED {
            let _ = CloseHandle(h);
            bail!("Another FocusPocus installation is running");
        }
        Ok(SetupLock(Handle(h)))
    }
}

fn destination(options: &Options) -> Result<PathBuf> {
    let directory = match &options.target {
        Some(p) => p.clone(),
        None => {
            PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is unavailable")?)
                .join("Programs")
                .join("FocusPocus")
        }
    };
    if !directory.is_absolute()
        || directory
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        bail!("The installation directory must be an absolute path without '..'");
    }
    let parent = directory
        .parent()
        .context("Invalid installation directory")?;
    // Never move or recursively remove a drive root, profile root, or system directory.
    if parent.parent().is_none() {
        bail!("Installing in a drive root is not supported");
    }
    for name in [
        "WINDIR",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "ProgramFiles",
        "ProgramFiles(x86)",
    ] {
        if let Some(root) = std::env::var_os(name) {
            if directory.as_os_str() == root {
                bail!("Refusing to replace {name}");
            }
        }
    }
    if directory.exists() && fs::symlink_metadata(&directory)?.file_type().is_symlink() {
        bail!("The installation directory cannot be a symbolic link");
    }
    Ok(directory)
}

fn read_record(directory: &Path) -> Result<InstallRecord> {
    let record: InstallRecord = serde_json::from_slice(&fs::read(directory.join(RECORD))?)?;
    if record.product != "FocusPocus" {
        bail!("This directory does not belong to FocusPocus");
    }
    for file in &record.files {
        safe_relative(file)?;
    }
    if record.id.len() > 80
        || !record
            .id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        bail!("Invalid installation record identifier");
    }
    Ok(record)
}

fn safe_relative(name: &str) -> Result<PathBuf> {
    let path = PathBuf::from(name);
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        || name.contains(':')
        || name.contains('\0')
    {
        bail!("Unsafe archive path: {name}");
    }
    Ok(path)
}

fn extract(payload: &[u8], stage: &Path) -> Result<Vec<String>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(payload))
        .context("The embedded application archive is damaged")?;
    let mut names = BTreeSet::new();
    let mut files = Vec::new();
    let mut total = 0u64;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let enclosed = entry
            .enclosed_name()
            .context("Unsafe path in application archive")?;
        let relative = safe_relative(&enclosed.to_string_lossy())?;
        if entry.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) {
            bail!("Symbolic links are not allowed in the application archive");
        }
        if entry.is_dir() {
            fs::create_dir_all(stage.join(relative))?;
            continue;
        }
        total = total
            .checked_add(entry.size())
            .context("Archive size overflow")?;
        if total > 1024 * 1024 * 1024 {
            bail!("Application archive exceeds the 1 GiB limit");
        }
        let key = relative.to_string_lossy().to_ascii_lowercase();
        if !names.insert(key) {
            bail!("Duplicate path in application archive");
        }
        let target = stage.join(&relative);
        fs::create_dir_all(target.parent().unwrap())?;
        let mut file = fs::File::create(&target)?;
        io::copy(&mut entry, &mut file)?; // ZipArchive verifies the CRC while reading.
        files.push(relative.to_string_lossy().into_owned());
    }
    for required in ["FocusPocus.exe", "FocusPocus.Engine.exe", "Uninstall.exe"] {
        if !stage.join(required).is_file() {
            bail!("The payload is missing {required}");
        }
    }
    Ok(files)
}

fn preserve_unowned(
    source: &Path,
    stage: &Path,
    relative: &Path,
    owned: &BTreeSet<String>,
) -> Result<()> {
    for entry in fs::read_dir(source.join(relative))? {
        let entry = entry?;
        let rel = relative.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            bail!("Remove symbolic links from the installation directory before upgrading");
        }
        if kind.is_dir() {
            preserve_unowned(source, stage, &rel, owned)?;
        } else if !owned.contains(&rel.to_string_lossy().to_ascii_lowercase())
            && !stage.join(&rel).exists()
            && rel != Path::new(RECORD)
        {
            fs::create_dir_all(stage.join(&rel).parent().unwrap())?;
            fs::copy(entry.path(), stage.join(rel))?;
        }
    }
    Ok(())
}

unsafe extern "system" fn close_window(hwnd: HWND, param: LPARAM) -> BOOL {
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == param.0 as u32 {
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    true.into()
}

fn close_installed_processes(directory: &Path) -> Result<()> {
    unsafe {
        let snapshot = Handle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snapshot.0, &mut entry).is_err() {
            return Ok(());
        }
        loop {
            let end = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
            if name.eq_ignore_ascii_case("FocusPocus.exe")
                || name.eq_ignore_ascii_case("FocusPocus.Engine.exe")
            {
                if let Ok(process) = OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
                    false,
                    entry.th32ProcessID,
                ) {
                    let process = Handle(process);
                    let mut path = [0u16; 32768];
                    let mut len = path.len() as u32;
                    if QueryFullProcessImageNameW(
                        process.0,
                        PROCESS_NAME_WIN32,
                        PWSTR(path.as_mut_ptr()),
                        &mut len,
                    )
                    .is_ok()
                    {
                        let path = PathBuf::from(String::from_utf16_lossy(&path[..len as usize]));
                        if path.parent().is_some_and(|p| {
                            p.as_os_str().eq_ignore_ascii_case(directory.as_os_str())
                        }) {
                            let _ = EnumWindows(
                                Some(close_window),
                                LPARAM(entry.th32ProcessID as isize),
                            );
                            if WaitForSingleObject(process.0, 2500) == WAIT_TIMEOUT {
                                TerminateProcess(process.0, 0)?;
                                WaitForSingleObject(process.0, 2500);
                            }
                        }
                    }
                }
            }
            if Process32NextW(snapshot.0, &mut entry).is_err() {
                break;
            }
        }
        Ok(())
    }
}

fn set_reg_string(key: HKEY, name: &str, value: &str) -> Result<()> {
    unsafe {
        let data = wide(value);
        let bytes = std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2);
        RegSetValueExW(key, pc(&wide(name)), None, REG_SZ, Some(bytes)).ok()?;
        Ok(())
    }
}

fn start_menu_link() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("APPDATA").context("APPDATA is unavailable")?)
            .join("Microsoft\\Windows\\Start Menu\\Programs\\FocusPocus.lnk"),
    )
}

fn register(directory: &Path) -> Result<()> {
    register_at(directory, UNINSTALL_KEY, &start_menu_link()?)?;
    // Retire the previous per-user entry only if it points at this exact folder.
    if registry_string(LEGACY_KEY, "InstallLocation").is_some_and(|p| {
        p.trim_end_matches(['\\', '/'])
            .eq_ignore_ascii_case(&directory.display().to_string())
    }) {
        unsafe {
            RegDeleteTreeW(HKEY_CURRENT_USER, pc(&wide(LEGACY_KEY))).ok()?;
        }
    }
    Ok(())
}

fn register_at(directory: &Path, registry_key: &str, shortcut: &Path) -> Result<()> {
    unsafe {
        let mut key = HKEY::default();
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            pc(&wide(registry_key)),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
        .ok()?;
        let result = (|| -> Result<()> {
            for (name, value) in [
                ("DisplayName", "FocusPocus".into()),
                ("DisplayVersion", VERSION.into()),
                ("Publisher", "Joshua Ezenwa".into()),
                ("InstallLocation", directory.display().to_string()),
                (
                    "DisplayIcon",
                    directory.join("FocusPocus.exe").display().to_string(),
                ),
                (
                    "UninstallString",
                    format!("\"{}\"", directory.join("Uninstall.exe").display()),
                ),
                (
                    "QuietUninstallString",
                    format!("\"{}\" --silent", directory.join("Uninstall.exe").display()),
                ),
            ] {
                set_reg_string(key, name, &value)?;
            }
            for name in ["NoModify", "NoRepair"] {
                RegSetValueExW(
                    key,
                    pc(&wide(name)),
                    None,
                    REG_DWORD,
                    Some(&1u32.to_le_bytes()),
                )
                .ok()?;
            }
            Ok(())
        })();
        let _ = RegCloseKey(key);
        result?;
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(pc(&wide(
            &directory.join("FocusPocus.exe").display().to_string(),
        )))?;
        link.SetWorkingDirectory(pc(&wide(&directory.display().to_string())))?;
        link.SetDescription(w!("FocusPocus — spotlight and input effects"))?;
        let persist: IPersistFile = windows::core::Interface::cast(&link)?;
        fs::create_dir_all(shortcut.parent().unwrap())?;
        persist.Save(pc(&wide(&shortcut.display().to_string())), true)?;
        Ok(())
    }
}

fn registry_string(subkey: &str, name: &str) -> Option<String> {
    unsafe {
        let mut size = 0u32;
        if RegGetValueW(
            HKEY_CURRENT_USER,
            pc(&wide(subkey)),
            pc(&wide(name)),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
        .is_err()
        {
            return None;
        }
        let mut data = vec![0u16; size as usize / 2];
        RegGetValueW(
            HKEY_CURRENT_USER,
            pc(&wide(subkey)),
            pc(&wide(name)),
            RRF_RT_REG_SZ,
            None,
            Some(data.as_mut_ptr() as _),
            Some(&mut size),
        )
        .ok()
        .ok()?;
        Some(
            String::from_utf16_lossy(&data)
                .trim_end_matches('\0')
                .to_owned(),
        )
    }
}

fn unregister(directory: &Path) -> Result<()> {
    unregister_at(directory, UNINSTALL_KEY, &start_menu_link()?)?;
    unsafe {
        let run = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
        if registry_string(run, "FocusPocus").is_some_and(|value| {
            value.to_ascii_lowercase().contains(
                &directory
                    .join("FocusPocus.Engine.exe")
                    .display()
                    .to_string()
                    .to_ascii_lowercase(),
            )
        }) {
            let mut key = HKEY::default();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                pc(&wide(run)),
                None,
                KEY_SET_VALUE,
                &mut key,
            )
            .is_ok()
            {
                let _ = RegDeleteValueW(key, w!("FocusPocus"));
                let _ = RegCloseKey(key);
            }
        }
        Ok(())
    }
}

fn unregister_at(directory: &Path, registry_key: &str, shortcut: &Path) -> Result<()> {
    if registry_string(registry_key, "InstallLocation")
        .is_some_and(|p| p.eq_ignore_ascii_case(&directory.display().to_string()))
    {
        unsafe {
            RegDeleteTreeW(HKEY_CURRENT_USER, pc(&wide(registry_key))).ok()?;
        }
        if shortcut.exists() {
            fs::remove_file(shortcut)?;
        }
    }
    Ok(())
}

fn install(payload: &[u8], directory: &Path, registered: bool) -> Result<()> {
    let parent = directory
        .parent()
        .context("Invalid installation directory")?;
    fs::create_dir_all(parent)?;
    let name = directory
        .file_name()
        .context("Invalid installation directory")?
        .to_string_lossy();
    let stage = parent.join(format!(".{name}.stage-{}", std::process::id()));
    let previous = parent.join(format!(".{name}.previous-{}", std::process::id()));
    if stage.exists() || previous.exists() {
        bail!(
            "A previous installation attempt needs attention: {}",
            stage.display()
        );
    }
    fs::create_dir(&stage)?;
    let prepared = (|| -> Result<()> {
        let mut files = extract(payload, &stage)?;
        if directory.exists() {
            let owned = if directory.join(RECORD).exists() {
                read_record(directory)?
                    .files
                    .into_iter()
                    .map(|f| f.to_ascii_lowercase())
                    .collect()
            } else {
                if !directory.join("FocusPocus.exe").exists()
                    || !directory.join("FocusPocus.Engine.exe").exists()
                {
                    bail!("The destination is not an existing FocusPocus installation");
                }
                BTreeSet::new()
            };
            preserve_unowned(directory, &stage, Path::new(""), &owned)?;
        }
        files.push(RECORD.into());
        let record = InstallRecord {
            product: "FocusPocus".into(),
            version: VERSION.into(),
            id: format!(
                "{}-{}",
                SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos(),
                std::process::id()
            ),
            files,
            registered,
        };
        fs::write(stage.join(RECORD), serde_json::to_vec_pretty(&record)?)?;
        Ok(())
    })();
    if let Err(error) = prepared {
        let _ = fs::remove_dir_all(&stage);
        return Err(error);
    }
    close_installed_processes(directory)?;
    let existed = directory.exists();
    if existed {
        fs::rename(directory, &previous)
            .context("Could not replace the running application; close FocusPocus and try again")?;
    }
    if let Err(error) = fs::rename(&stage, directory) {
        if existed {
            let _ = fs::rename(&previous, directory);
        }
        let _ = fs::remove_dir_all(&stage);
        return Err(error.into());
    }
    if registered {
        register(directory).context("The files were installed, but Windows registration failed. Run Setup again to repair it")?;
    }
    // previous is a sibling we created ourselves, and all unowned files were copied.
    if existed {
        fs::remove_dir_all(previous)
            .context("Installed successfully, but the previous version could not be removed")?;
    }
    Ok(())
}

fn remove_install(directory: &Path) -> Result<()> {
    let record = read_record(directory)?;
    close_installed_processes(directory)?;
    if record.registered {
        unregister(directory)?;
    }
    let mut directories = BTreeSet::new();
    for file in record.files.iter().filter(|f| f.as_str() != RECORD) {
        let relative = safe_relative(file)?;
        let target = directory.join(&relative);
        // Do not traverse junctions/symlinks introduced after installation.
        let mut cursor = directory.to_path_buf();
        for part in relative.components() {
            cursor.push(part);
            if cursor.exists() && fs::symlink_metadata(&cursor)?.file_type().is_symlink() {
                bail!("Refusing to uninstall through a symbolic link");
            }
        }
        if target.is_file() {
            fs::remove_file(&target)
                .with_context(|| format!("Could not remove {}", target.display()))?;
        }
        let mut parent = relative.parent();
        while let Some(p) = parent {
            if p.as_os_str().is_empty() {
                break;
            }
            directories.insert(directory.join(p));
            parent = p.parent();
        }
    }
    fs::remove_file(directory.join(RECORD))?;
    let mut directories: Vec<_> = directories.into_iter().collect();
    directories.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    for dir in directories {
        let _ = fs::remove_dir(dir);
    }
    let _ = fs::remove_dir(directory);
    // User settings in APPDATA and unowned files are deliberately retained.
    Ok(())
}

fn uninstall(options: &Options) -> Result<()> {
    let own = std::env::current_exe()?;
    let directory = match &options.target {
        Some(_) => destination(options)?,
        None => own
            .parent()
            .context("Missing application directory")?
            .to_path_buf(),
    };
    read_record(&directory)?;
    if !options.silent && !options.cleanup && message("¿Desinstalar FocusPocus? / Uninstall FocusPocus?\n\nSe conservará tu configuración. / Your settings will be preserved.",MB_YESNO|MB_ICONQUESTION)!=IDYES{return Ok(());}
    if options.cleanup {
        if let Some(pid) = options.parent {
            unsafe {
                if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                    let handle = Handle(handle);
                    if WaitForSingleObject(handle.0, 10000) == WAIT_TIMEOUT {
                        bail!("The uninstaller is still running");
                    }
                }
            }
        }
    }
    let _lock = setup_lock()?;
    if own.parent().is_some_and(|p| p == directory) && !options.cleanup {
        let helper = std::env::temp_dir().join(format!(
            "FocusPocus-Uninstall-{}.exe",
            read_record(&directory)?.id
        ));
        fs::copy(&own, &helper)?;
        let mut command = Command::new(helper);
        command
            .args([
                "--cleanup",
                "--parent",
                &std::process::id().to_string(),
                "--target",
            ])
            .arg(&directory)
            .creation_flags(0x08000000);
        if options.silent {
            command.arg("--silent");
        }
        command.spawn()?;
        return Ok(());
    }
    remove_install(&directory)?;
    if !options.silent {
        message(
            "FocusPocus se ha desinstalado. / FocusPocus has been uninstalled.",
            MB_OK | MB_ICONINFORMATION,
        );
    }
    Ok(())
}

pub fn setup_main(payload: &[u8]) {
    let result = (|| -> Result<()> {
        let options = Options::parse()?;
        let _lock = setup_lock()?;
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        if options.uninstall {
            return uninstall(&options);
        }
        if payload.is_empty() {
            bail!("This development build has no application payload. Run scripts/build.ps1 to create the distributable installer");
        }
        let directory = destination(&options)?;
        if !options.silent && message(&format!("Instalar / Install FocusPocus {VERSION}\n\n{}\n\nSolo para tu usuario, sin permisos de administrador.\nFor your user only; no administrator permission is required.\n\nSe cerrará la versión anterior si está abierta.\nThe previous version will be closed if it is running.",directory.display()),MB_OKCANCEL|MB_ICONINFORMATION)!=IDOK{return Ok(());}
        install(payload, &directory, !options.no_registration)?;
        let launch=!options.no_launch && (options.silent || message("Instalación completada. ¿Abrir FocusPocus?\nInstallation complete. Open FocusPocus?",MB_YESNO|MB_ICONINFORMATION)==IDYES);
        if launch {
            Command::new(directory.join("FocusPocus.exe"))
                .creation_flags(0x08000000)
                .spawn()?;
        }
        Ok(())
    })();
    finish(result);
}
pub fn uninstall_main() {
    let result = (|| {
        let options = Options::parse()?;
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        uninstall(&options)
    })();
    finish(result);
}
fn finish(result: Result<()>) {
    if let Err(error) = result {
        let silent = std::env::args().any(|a| a == "--silent");
        if !silent {
            message(&format!("No se pudo completar la operación. / The operation could not be completed.\n\n{error:#}"),MB_OK|MB_ICONERROR);
        }
        if let Some(path) = std::env::var_os("FOCUSPOCUS_SETUP_LOG") {
            let _ = fs::write(path, format!("{error:#}"));
        }
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn payload(extra: &str) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for name in [
            "FocusPocus.exe",
            "FocusPocus.Engine.exe",
            "Uninstall.exe",
            extra,
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"test").unwrap();
        }
        zip.finish().unwrap().into_inner()
    }
    fn test_dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "focuspocus-installer-test-{}-{name}",
            std::process::id()
        ))
    }
    #[test]
    fn rejects_zip_slip() {
        let dir = test_dir("slip");
        fs::create_dir_all(&dir).unwrap();
        assert!(extract(&payload("../escaped.txt"), &dir).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn upgrades_and_uninstalls_without_deleting_user_files() {
        let dir = test_dir("upgrade");
        install(&payload("old.txt"), &dir, false).unwrap();
        fs::write(dir.join("personal.txt"), "keep").unwrap();
        install(&payload("new.txt"), &dir, false).unwrap();
        assert!(!dir.join("old.txt").exists());
        assert!(dir.join("new.txt").exists());
        remove_install(&dir).unwrap();
        assert_eq!(
            fs::read_to_string(dir.join("personal.txt")).unwrap(),
            "keep"
        );
        fs::remove_file(dir.join("personal.txt")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn failed_extraction_leaves_previous_version_intact() {
        let dir = test_dir("rollback");
        install(&payload("original.txt"), &dir, false).unwrap();
        assert!(install(b"broken", &dir, false).is_err());
        assert!(dir.join("original.txt").exists());
        remove_install(&dir).unwrap();
    }

    #[test]
    fn windows_registration_and_shortcut_roundtrip() {
        let dir = test_dir("registration");
        fs::create_dir_all(&dir).unwrap();
        let key = format!("Software\\FocusPocus\\Tests\\Setup-{}", std::process::id());
        let shortcut = dir.join("test.lnk");
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        }
        register_at(&dir, &key, &shortcut).unwrap();
        assert_eq!(
            registry_string(&key, "DisplayName").as_deref(),
            Some("FocusPocus")
        );
        assert!(shortcut.is_file());
        unregister_at(&dir.join("other"), &key, &shortcut).unwrap();
        assert!(shortcut.exists());
        unregister_at(&dir, &key, &shortcut).unwrap();
        assert!(registry_string(&key, "DisplayName").is_none());
        assert!(!shortcut.exists());
        fs::remove_dir(&dir).unwrap();
        unsafe {
            CoUninitialize();
        }
    }
}
