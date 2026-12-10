//! Fonctions propres à Windows : lecteurs réseau, boîtes de message, instance unique, navigateur et choix
//! d'un dossier.

use std::ffi::{OsStr, OsString};
use std::num::NonZeroIsize;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_MORE_DATA, ERROR_SUCCESS, NO_ERROR, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Console::{AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows_sys::Win32::NetworkManagement::WNet::{WNetGetUniversalNameW, UNIVERSAL_NAME_INFOW, UNIVERSAL_NAME_INFO_LEVEL};
use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
use windows_sys::Win32::System::Threading::{CreateMutexW, OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST,
    SW_SHOWNORMAL,
};

const DRIVE_REMOTE: u32 = 4;

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Chemin sur une lettre de lecteur réseau (ex. `Z:\AutoForum`) ?
pub fn is_network_drive(p: &Path) -> bool {
    let s = p.to_string_lossy();
    let b = s.as_bytes();
    if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
        let root = wide(OsStr::new(&format!("{}:\\", b[0] as char)));
        unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
    } else {
        false
    }
}

/// Chemin réseau complet (`\\serveur\partage\…`) d'un chemin situé sur un lecteur réseau.
pub fn to_unc(p: &Path) -> Option<PathBuf> {
    if !is_network_drive(p) {
        return None;
    }
    let path = wide(p.as_os_str());
    let mut size: u32 = 2048;
    for _ in 0..3 {
        // tampon aligné (la structure renvoyée contient un pointeur)
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let mut len = (buf.len() * 8) as u32;
        let r = unsafe { WNetGetUniversalNameW(path.as_ptr(), UNIVERSAL_NAME_INFO_LEVEL, buf.as_mut_ptr().cast(), &mut len) };
        if r == NO_ERROR {
            let info = unsafe { &*(buf.as_ptr() as *const UNIVERSAL_NAME_INFOW) };
            let ptr = info.lpUniversalName;
            if ptr.is_null() {
                return None;
            }
            let n = (0..).take_while(|&i| unsafe { *ptr.add(i) } != 0).count();
            let s = unsafe { std::slice::from_raw_parts(ptr, n) };
            let unc = PathBuf::from(OsString::from_wide(s));
            // seul un vrai chemin réseau (\\serveur\partage\…) est utile
            return unc.to_string_lossy().starts_with("\\\\").then_some(unc);
        }
        if r != ERROR_MORE_DATA {
            return None;
        }
        size = len.max(size * 2);
    }
    None
}

/// Boîte de message (erreur au démarrage, application déjà ouverte…).
pub fn message_box(title: &str, text: &str, error: bool) {
    let t = wide(OsStr::new(title));
    let m = wide(OsStr::new(text));
    let icon = if error { MB_ICONERROR } else { MB_ICONINFORMATION };
    unsafe {
        MessageBoxW(std::ptr::null_mut(), m.as_ptr(), t.as_ptr(), MB_OK | icon | MB_SETFOREGROUND | MB_TOPMOST);
    }
}

/// Première instance de l'application pour cet utilisateur ? (le verrou reste pris jusqu'à la fin du processus)
pub fn first_instance(name: &str) -> bool {
    let w = wide(OsStr::new(name));
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, w.as_ptr());
        if h.is_null() {
            return true; // vérification impossible : on démarre quand même
        }
        GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Ouvre une adresse ou un dossier avec l'application par défaut (navigateur, Explorateur).
pub fn shell_open(target: &str) -> bool {
    let op = wide(OsStr::new("open"));
    let f = wide(OsStr::new(target));
    let r = unsafe {
        ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), f.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL)
    };
    r as isize > 32
}

/// Navigateur capable d'ouvrir l'interface dans sa propre fenêtre (mode « application ») : Edge, sinon Chrome.
pub fn app_browser() -> Option<PathBuf> {
    let mut cands = Vec::new();
    for (vars, rel) in [
        (["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"], r"Microsoft\Edge\Application\msedge.exe"),
        (["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"], r"Google\Chrome\Application\chrome.exe"),
    ] {
        for v in vars {
            if let Some(base) = std::env::var_os(v).filter(|b| !b.is_empty()) {
                cands.push(PathBuf::from(base).join(rel));
            }
        }
    }
    cands.into_iter().find(|p| p.is_file())
}

/// Fenêtre propriétaire de la boîte de dialogue : celle du navigateur où l'utilisateur vient de cliquer, pour que
/// la boîte s'affiche devant elle et non derrière.
struct Owner(NonZeroIsize);

impl HasWindowHandle for Owner {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(self.0))) })
    }
}

impl HasDisplayHandle for Owner {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::windows())
    }
}

/// Boîte de dialogue « Choisir un dossier » (les dossiers réseau y sont accessibles).
pub fn pick_folder(initial: Option<&Path>) -> Option<PathBuf> {
    let mut d = rfd::FileDialog::new().set_title("Dossier des données d'AutoForum Search");
    if let Some(p) = initial.filter(|p| p.is_dir()) {
        d = d.set_directory(p);
    }
    if let Some(h) = NonZeroIsize::new(unsafe { GetForegroundWindow() } as isize) {
        d = d.set_parent(&Owner(h));
    }
    d.pick_folder()
}

/// Attend la fin d'un processus (fermeture de l'application ouverte avant une mise à jour du programme).
pub fn wait_process_exit(pid: u32, timeout_ms: u32) -> bool {
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return true; // processus déjà terminé
        }
        let r = WaitForSingleObject(h, timeout_ms);
        CloseHandle(h);
        r == WAIT_OBJECT_0
    }
}

/// Lancé depuis une invite de commandes : affiche les résultats dans sa console (programme sans console propre).
pub fn attach_parent_console() {
    unsafe {
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        if h.is_null() || h as isize == -1 {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

fn reg_string(root: HKEY, subkey: &str, value: &str) -> Option<String> {
    let k = wide(OsStr::new(subkey));
    let v = wide(OsStr::new(value));
    let mut size: u32 = 0;
    let r = unsafe {
        RegGetValueW(root, k.as_ptr(), v.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), &mut size)
    };
    if r != ERROR_SUCCESS || size == 0 {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2) + 1];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(root, k.as_ptr(), v.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut len)
    };
    if r != ERROR_SUCCESS {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]).trim().to_string()).filter(|s| !s.is_empty())
}

/// Nom lisible de la version de Windows (« Windows 11 Pro (23H2, build 22631) ») et numéro de build.
pub fn os_description() -> (String, u32) {
    const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let product = reg_string(HKEY_LOCAL_MACHINE, KEY, "ProductName").unwrap_or_else(|| "Windows".into());
    let build: u32 = reg_string(HKEY_LOCAL_MACHINE, KEY, "CurrentBuild").and_then(|b| b.parse().ok()).unwrap_or(0);
    // ProductName indique encore « Windows 10 » sous Windows 11 : le numéro de build fait foi
    let name = if build >= 22000 && product.contains("Windows 10") { product.replace("Windows 10", "Windows 11") } else { product };
    let mut details = Vec::new();
    if let Some(v) = reg_string(HKEY_LOCAL_MACHINE, KEY, "DisplayVersion") {
        details.push(v);
    }
    if build != 0 {
        details.push(format!("build {build}"));
    }
    let text = if details.is_empty() { name } else { format!("{name} ({})", details.join(", ")) };
    (text, build)
}

/// Navigateur par défaut de l'utilisateur (pour les adresses https), d'après son identifiant d'association
/// (chaîne vide si son nom n'est pas reconnu).
pub fn default_browser() -> Option<String> {
    let prog = reg_string(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
        "ProgId",
    )?;
    let p = prog.to_lowercase();
    let name = [
        ("msedge", "Microsoft Edge"),
        ("chrome", "Google Chrome"),
        ("firefox", "Mozilla Firefox"),
        ("brave", "Brave"),
        ("opera", "Opera"),
        ("vivaldi", "Vivaldi"),
        ("ie.http", "Internet Explorer"),
    ]
    .iter()
    .find(|(k, _)| p.starts_with(k))
    .map(|(_, n)| n.to_string());
    // identifiant inconnu : navigateur présent, mais sans nom lisible
    Some(name.unwrap_or_default())
}
